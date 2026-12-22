use std::{
    collections::{HashMap, hash_map::Entry},
    sync::Arc,
};

use chrono::NaiveDate;
use stockstar_core::{Currency, Period, clean_text};

use super::tree::{Node, XbrlError, visit_children};

const XBRLI: &str = "http://www.xbrl.org/2003/instance";
const LINK: &str = "http://www.xbrl.org/2003/linkbase";

/// An XBRL instance: a flat list of facts, and the contexts and units that
/// give them meaning.
#[derive(Debug, Default)]
pub struct Instance {
    pub schema_refs: Vec<String>,
    pub facts: Vec<Fact>,
    pub contexts: HashMap<String, Context>,
    pub units: HashMap<String, Unit>,
    /// Elements that are neither facts nor XBRL structure, such as tuples.
    pub unread_elements: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    /// The entity identifier, for example a scrip code.
    pub entity: String,
    /// `None` when the dates are missing, malformed or in the wrong order.
    pub period: Option<Period>,
    /// True when the context covers only part of the company, for example one
    /// business segment.
    pub has_dimensions: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unit {
    Money(Currency),
    PerShare(Currency),
    Shares,
    Pure,
    Other(String),
}

#[derive(Debug, Clone)]
pub struct Fact {
    pub namespace: Arc<str>,
    /// The tag without its prefix.
    pub name: String,
    pub context_id: String,
    pub unit_id: Option<String>,
    /// `None` when the fact is marked nil or is empty.
    pub value: Option<String>,
}

impl Instance {
    pub fn parse(bytes: &[u8]) -> Result<Self, XbrlError> {
        let mut instance = Self::default();
        visit_children(bytes, (XBRLI, "xbrl"), |node| instance.add(node))?;
        Ok(instance)
    }

    pub fn context(&self, fact: &Fact) -> Option<&Context> {
        self.contexts.get(&fact.context_id)
    }

    pub fn unit(&self, fact: &Fact) -> Option<&Unit> {
        self.units.get(fact.unit_id.as_ref()?)
    }

    fn add(&mut self, node: Node) -> Result<(), XbrlError> {
        match &*node.namespace {
            XBRLI => match node.name.as_str() {
                "context" => insert_unique(&mut self.contexts, &node, read_context(&node))?,
                "unit" => insert_unique(&mut self.units, &node, read_unit(&node))?,
                _ => self.unread_elements += 1,
            },
            LINK => {
                if node.name == "schemaRef" {
                    self.schema_refs
                        .extend(node.attribute("href").map(clean_text));
                }
            }
            _ => match node.attribute("contextRef") {
                Some(context) => {
                    let nil = matches!(node.attribute("nil"), Some("true" | "1"));
                    let text = node.text.trim();
                    self.facts.push(Fact {
                        context_id: context.trim().to_owned(),
                        unit_id: node.attribute("unitRef").map(|u| u.trim().to_owned()),
                        value: (!nil && !text.is_empty()).then(|| text.to_owned()),
                        namespace: node.namespace,
                        name: node.name,
                    });
                }
                None => self.unread_elements += 1,
            },
        }
        Ok(())
    }
}

fn insert_unique<T>(map: &mut HashMap<String, T>, node: &Node, value: T) -> Result<(), XbrlError> {
    let id = node.attribute("id").unwrap_or_default().trim();
    match map.entry(id.to_owned()) {
        Entry::Occupied(_) => Err(XbrlError::DuplicateId(clean_text(id))),
        Entry::Vacant(slot) => {
            slot.insert(value);
            Ok(())
        }
    }
}

fn read_context(node: &Node) -> Context {
    let entity = node.child("entity");
    let identifier = entity.and_then(|e| e.child("identifier"));
    let holds_members = |n: Option<&Node>| n.is_some_and(|n| !n.children.is_empty());
    Context {
        entity: identifier.map(|n| clean_text(&n.text)).unwrap_or_default(),
        period: node.child("period").and_then(read_period),
        has_dimensions: holds_members(node.child("scenario"))
            || holds_members(entity.and_then(|e| e.child("segment"))),
    }
}

fn read_period(node: &Node) -> Option<Period> {
    // A date with a time means something different in XBRL (midnight is the end
    // of the day before), so only plain dates are accepted.
    let date = |name| {
        let text = node.child(name)?.text.trim();
        NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()
    };
    if node.child("instant").is_some() {
        return date("instant").map(Period::Instant);
    }
    Period::duration(date("startDate")?, date("endDate")?).ok()
}

fn read_unit(node: &Node) -> Unit {
    if let Some(divide) = node.child("divide") {
        let side = |name| divide.child(name).map(read_measures);
        if let (Some([top]), Some([bottom])) = (
            side("unitNumerator").as_deref(),
            side("unitDenominator").as_deref(),
        ) && let (Unit::Money(currency), Unit::Shares) = (top, bottom)
        {
            return Unit::PerShare(*currency);
        }
        return Unit::Other("ratio".to_owned());
    }
    let mut measures = read_measures(node);
    match (measures.pop(), measures.is_empty()) {
        (Some(unit), true) => unit,
        _ => Unit::Other("compound".to_owned()),
    }
}

fn read_measures(node: &Node) -> Vec<Unit> {
    let measures = node.children.iter().filter(|c| c.name == "measure");
    measures
        .map(|measure| {
            let text = measure.text.trim();
            let (prefix, name) = text.split_once(':').unwrap_or(("", text));
            match (prefix, name) {
                (_, "shares") => Unit::Shares,
                (_, "pure") => Unit::Pure,
                ("iso4217", code) => code
                    .parse()
                    .map(Unit::Money)
                    .unwrap_or_else(|_| Unit::Other(clean_text(text))),
                _ => Unit::Other(clean_text(text)),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <x:xbrl xmlns:x="{XBRLI}" xmlns:link="{LINK}" xmlns:t="urn:test"
                xmlns:xlink="http://www.w3.org/1999/xlink"
                xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">{body}</x:xbrl>"#
        )
    }

    fn parse(body: &str) -> Instance {
        Instance::parse(wrap(body).as_bytes()).unwrap()
    }

    #[test]
    fn reads_facts_contexts_and_units() {
        let instance = parse(
            r#"<link:schemaRef xlink:href="results.xsd"/>
            <x:context id="c1"><x:entity><x:identifier scheme="s">500001</x:identifier></x:entity>
              <x:period><x:startDate>2025-04-01</x:startDate><x:endDate>2025-06-30</x:endDate></x:period></x:context>
            <x:unit id="u1"><x:measure>iso4217:INR</x:measure></x:unit>
            <t:Sales contextRef="c1" unitRef="u1" decimals="-7"> 1230000000 </t:Sales>
            <t:Name contextRef="c1">Bolts &amp; Nuts &#38; Co</t:Name>"#,
        );
        assert_eq!(instance.schema_refs, ["results.xsd"]);
        let [sales, name] = &instance.facts[..] else {
            panic!("two facts expected")
        };
        assert_eq!(sales.value.as_deref(), Some("1230000000"));
        assert_eq!(instance.unit(sales), Some(&Unit::Money(Currency::INR)));
        let context = instance.context(sales).unwrap();
        assert_eq!(context.entity, "500001");
        assert_eq!(
            context.period.unwrap().to_string(),
            "2025-04-01..2025-06-30"
        );
        assert!(!context.has_dimensions);
        assert_eq!(name.value.as_deref(), Some("Bolts & Nuts & Co"));
    }

    #[test]
    fn nil_and_empty_facts_have_no_value() {
        let instance = parse(
            r#"<t:A contextRef="c" xsi:nil="true"/><t:B contextRef="c"/><t:C contextRef="c">0</t:C>"#,
        );
        let values: Vec<_> = instance.facts.iter().map(|f| f.value.as_deref()).collect();
        assert_eq!(values, [None, None, Some("0")]);
    }

    #[test]
    fn dimensions_are_found_in_segment_and_scenario() {
        let instance = parse(
            r#"<x:context id="seg"><x:entity><x:segment><t:member/></x:segment></x:entity></x:context>
            <x:context id="sce"><x:entity/><x:scenario><t:member/></x:scenario></x:context>
            <x:context id="none"><x:entity><x:segment/></x:entity><x:scenario/></x:context>"#,
        );
        assert!(instance.contexts["seg"].has_dimensions);
        assert!(instance.contexts["sce"].has_dimensions);
        assert!(!instance.contexts["none"].has_dimensions);
    }

    #[test]
    fn unusable_periods_are_not_guessed() {
        let context = |id: &str, period: &str| {
            format!(r#"<x:context id="{id}"><x:period>{period}</x:period></x:context>"#)
        };
        let body = [
            context("time", "<x:instant>2025-03-31T00:00:00</x:instant>"),
            context(
                "back",
                "<x:startDate>2025-06-30</x:startDate><x:endDate>2025-04-01</x:endDate>",
            ),
            context("half", "<x:startDate>2025-06-30</x:startDate>"),
            context("forever", "<x:forever/>"),
        ];
        let instance = parse(&body.concat());
        assert_eq!(instance.contexts.len(), 4);
        assert!(instance.contexts.values().all(|c| c.period.is_none()));
    }

    #[test]
    fn reads_per_share_units() {
        let instance = parse(
            r#"<x:unit id="eps"><x:divide><x:unitNumerator><x:measure>iso4217:INR</x:measure></x:unitNumerator>
            <x:unitDenominator><x:measure>x:shares</x:measure></x:unitDenominator></x:divide></x:unit>
            <x:unit id="odd"><x:measure>t:barrels</x:measure></x:unit>"#,
        );
        assert_eq!(instance.units["eps"], Unit::PerShare(Currency::INR));
        assert_eq!(instance.units["odd"], Unit::Other("t:barrels".into()));
    }

    #[test]
    fn refuses_doctype_and_custom_entities() {
        let doctype = format!(
            r#"<!DOCTYPE x [<!ENTITY e SYSTEM "file:///etc/passwd">]>{}"#,
            "<x/>"
        );
        assert_eq!(
            Instance::parse(doctype.as_bytes()).unwrap_err(),
            XbrlError::Doctype
        );

        let entity = wrap(r#"<t:A contextRef="c">&e;</t:A>"#);
        assert_eq!(
            Instance::parse(entity.as_bytes()).unwrap_err(),
            XbrlError::CustomEntity("e".into())
        );
        let in_attribute = wrap(r#"<t:A contextRef="&e;">1</t:A>"#);
        assert!(matches!(
            Instance::parse(in_attribute.as_bytes()),
            Err(XbrlError::Xml(_))
        ));
    }

    #[test]
    fn refuses_files_that_exceed_limits() {
        let deep = wrap(&("<t:a>".repeat(40) + &"</t:a>".repeat(40)));
        assert_eq!(
            Instance::parse(deep.as_bytes()).unwrap_err(),
            XbrlError::LimitExceeded("deeper nesting")
        );
        let many = wrap(&"<t:a/>".repeat(500_001));
        assert_eq!(
            Instance::parse(many.as_bytes()).unwrap_err(),
            XbrlError::LimitExceeded("more elements")
        );
        let attributes: String = (0..300).map(|i| format!(r#" a{i}="1""#)).collect();
        let wide = wrap(&format!("<t:a{attributes}/>"));
        assert_eq!(
            Instance::parse(wide.as_bytes()).unwrap_err(),
            XbrlError::LimitExceeded("more attributes on one element")
        );
    }

    #[test]
    fn refuses_other_files() {
        assert_eq!(
            Instance::parse(b"<html></html>").unwrap_err(),
            XbrlError::NotXbrl("html".into())
        );
        assert_eq!(
            Instance::parse(b"\xff\xfe<").unwrap_err(),
            XbrlError::NotUtf8
        );
        assert!(matches!(
            Instance::parse(b"plain text"),
            Err(XbrlError::Xml(_))
        ));
        let cut = wrap("<t:A contextRef=\"c\">1</t:A>");
        assert_eq!(
            Instance::parse(&cut.as_bytes()[..cut.len() - 9]).unwrap_err(),
            XbrlError::Truncated
        );
        let twice = wrap(r#"<x:unit id="u"/><x:unit id="u"/>"#);
        assert_eq!(
            Instance::parse(twice.as_bytes()).unwrap_err(),
            XbrlError::DuplicateId("u".into())
        );
    }

    #[test]
    fn accepts_a_byte_order_mark() {
        let text = format!("\u{feff}{}", wrap(""));
        assert!(Instance::parse(text.as_bytes()).is_ok());
    }
}
