//! A stand-in for Kite on this computer. It records each request, so tests can
//! check what was asked for and how often.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    /// From the address, or from the form for a POST.
    pub fields: HashMap<String, String>,
    pub headers: HashMap<String, String>,
}

type Answer = dyn Fn(&Request) -> (u16, String) + Send + Sync;

pub struct FakeKite {
    pub address: String,
    log: Arc<Mutex<Vec<Request>>>,
}

impl FakeKite {
    pub async fn start(answer: impl Fn(&Request) -> (u16, String) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let answer: Arc<Answer> = Arc::new(answer);
        let shared = Arc::clone(&log);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, Arc::clone(&answer), Arc::clone(&shared)));
            }
        });
        Self { address, log }
    }

    /// The requests since the last call.
    pub fn take_requests(&self) -> Vec<Request> {
        std::mem::take(&mut self.log.lock().unwrap())
    }
}

async fn serve(stream: TcpStream, answer: Arc<Answer>, log: Arc<Mutex<Vec<Request>>>) {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    let mut parts = line.split_whitespace().map(str::to_owned);
    let mut request = Request {
        method: parts.next().unwrap_or_default(),
        ..Default::default()
    };
    let target = parts.next().unwrap_or_default();
    loop {
        line.clear();
        stream.read_line(&mut line).await.unwrap();
        let Some((name, value)) = line.trim().split_once(": ") else {
            break;
        };
        request
            .headers
            .insert(name.to_ascii_lowercase(), value.to_owned());
    }
    let length = request
        .headers
        .get("content-length")
        .map_or(0, |l| l.parse().unwrap());
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.unwrap();

    let form = String::from_utf8(body).unwrap();
    let url = reqwest::Url::parse(&format!("http://kite{target}")).unwrap();
    let form = reqwest::Url::parse(&format!("http://kite/?{form}")).unwrap();
    request.path = url.path().to_owned();
    let pairs = url.query_pairs().chain(form.query_pairs());
    request.fields = pairs
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    let (status, body) = answer(&request);
    log.lock().unwrap().push(request);
    let head = format!(
        "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nlocation: /elsewhere\r\nconnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(&[head.as_bytes(), body.as_bytes()].concat())
        .await
        .unwrap();
}
