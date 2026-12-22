use std::{collections::HashSet, sync::Arc};

use quick_xml::{
    NsReader, XmlVersion,
    events::{BytesStart, Event},
    name::ResolveResult,
};
use stockstar_core::clean_text;
use thiserror::Error;

const MAX_DEPTH: usize = 32;
const MAX_ELEMENTS: usize = 500_000;
const MAX_ATTRIBUTES: usize = 256;
const MAX_NAMESPACE_BYTES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum XbrlError {
    #[error("the file is not UTF-8 text")]
    NotUtf8,
    #[error("the file is not valid XML: {0}")]
    Xml(String),
    #[error("the file has a DOCTYPE, which is refused because it can hide unsafe content")]
    Doctype,
    #[error("the file uses the custom entity &{0};, which is refused")]
    CustomEntity(String),
    #[error("the file has {0} than this importer accepts")]
    LimitExceeded(&'static str),
    #[error("this is not an XBRL instance file; its outer element is <{0}>")]
    NotXbrl(String),
    #[error("the file ends before its outer element is closed")]
    Truncated,
    #[error("two contexts or units share the id {0}")]
    DuplicateId(String),
}

impl XbrlError {
    fn xml(error: impl std::fmt::Display) -> Self {
        Self::Xml(clean_text(&error.to_string()))
    }
}

/// One element with everything inside it.
#[derive(Debug)]
pub(super) struct Node {
    pub namespace: Arc<str>,
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<Node>,
}

impl Node {
    /// Looks an attribute up by its name without a prefix.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        let found = self.attributes.iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value.as_str())
    }

    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn is(&self, namespace: &str, name: &str) -> bool {
        &*self.namespace == namespace && self.name == name
    }
}

/// Reads the document and passes each direct child of the root to `visit`, so
/// that only one of them is held as a tree at a time.
pub(super) fn visit_children(
    bytes: &[u8],
    root: (&str, &str),
    mut visit: impl FnMut(Node) -> Result<(), XbrlError>,
) -> Result<(), XbrlError> {
    let text = std::str::from_utf8(bytes).map_err(|_| XbrlError::NotUtf8)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = NsReader::from_str(text);
    reader.config_mut().expand_empty_elements = true;

    let mut namespaces: HashSet<Arc<str>> = HashSet::new();
    let mut open: Vec<Node> = Vec::new();
    let mut elements = 0_usize;
    let mut inside_root = false;
    let mut root_closed = false;

    loop {
        let (resolved, event) = reader.read_resolved_event().map_err(XbrlError::xml)?;
        match event {
            Event::Start(start) => {
                elements += 1;
                if elements > MAX_ELEMENTS {
                    return Err(XbrlError::LimitExceeded("more elements"));
                }
                if open.len() >= MAX_DEPTH {
                    return Err(XbrlError::LimitExceeded("deeper nesting"));
                }
                let namespace = intern(&mut namespaces, resolved)?;
                let node = start_node(namespace, &start)?;
                if inside_root {
                    open.push(node);
                } else if !root_closed && node.is(root.0, root.1) {
                    inside_root = true;
                } else {
                    return Err(XbrlError::NotXbrl(clean_text(&node.name)));
                }
            }
            Event::End(_) => match open.pop() {
                Some(node) => match open.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => visit(node)?,
                },
                None => {
                    inside_root = false;
                    root_closed = true;
                }
            },
            Event::Text(text) => {
                if let Some(node) = open.last_mut() {
                    node.text.push_str(&text.xml10_content());
                }
            }
            Event::CData(data) => {
                if let Some(node) = open.last_mut() {
                    node.text.push_str(&data.xml10_content());
                }
            }
            Event::GeneralRef(entity) => {
                let resolved = match entity.resolve_char_ref().map_err(XbrlError::xml)? {
                    Some(ch) => ch,
                    None => {
                        let name = entity.xml10_content();
                        predefined_entity(&name)
                            .ok_or_else(|| XbrlError::CustomEntity(clean_text(&name)))?
                    }
                };
                if let Some(node) = open.last_mut() {
                    node.text.push(resolved);
                }
            }
            Event::DocType(_) => return Err(XbrlError::Doctype),
            Event::Eof if root_closed => return Ok(()),
            Event::Eof if inside_root => return Err(XbrlError::Truncated),
            Event::Eof => return Err(XbrlError::xml("it holds no elements")),
            Event::Empty(_) | Event::Comment(_) | Event::Decl(_) | Event::PI(_) => {}
        }
    }
}

/// Shares one copy of each namespace, which can be long and is repeated on
/// every element.
fn intern(seen: &mut HashSet<Arc<str>>, resolved: ResolveResult) -> Result<Arc<str>, XbrlError> {
    let namespace = match resolved {
        ResolveResult::Bound(ns) => ns.0,
        ResolveResult::Unbound => "",
        ResolveResult::Unknown(prefix) => {
            return Err(XbrlError::xml(format!("undeclared prefix {prefix:?}")));
        }
    };
    if namespace.len() > MAX_NAMESPACE_BYTES {
        return Err(XbrlError::LimitExceeded("a longer namespace"));
    }
    if let Some(shared) = seen.get(namespace) {
        return Ok(Arc::clone(shared));
    }
    let shared: Arc<str> = namespace.into();
    seen.insert(Arc::clone(&shared));
    Ok(shared)
}

fn start_node(namespace: Arc<str>, start: &BytesStart) -> Result<Node, XbrlError> {
    let mut attributes = Vec::new();
    for (index, attribute) in start.attributes().enumerate() {
        if index >= MAX_ATTRIBUTES {
            return Err(XbrlError::LimitExceeded("more attributes on one element"));
        }
        let attribute = attribute.map_err(XbrlError::xml)?;
        if attribute.key.as_namespace_binding().is_some() {
            continue;
        }
        // Resolves only the entities built into XML; any other is an error.
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(XbrlError::xml)?;
        attributes.push((
            attribute.key.local_name().as_ref().to_owned(),
            value.into_owned(),
        ));
    }
    Ok(Node {
        namespace,
        name: start.local_name().as_ref().to_owned(),
        attributes,
        text: String::new(),
        children: Vec::new(),
    })
}

fn predefined_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => return None,
    })
}
