//! A stand-in for a price source on this computer. It records the path of each
//! request, so tests can check what was asked for and how often.

use std::sync::{Arc, Mutex};

use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

type Answer = dyn Fn(&str) -> (u16, Vec<u8>) + Send + Sync;

pub struct FakeServer {
    pub address: String,
    log: Arc<Mutex<Vec<String>>>,
    tokens: Arc<Mutex<Vec<String>>>,
}

impl FakeServer {
    pub async fn start(answer: impl Fn(&str) -> (u16, Vec<u8>) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let answer: Arc<Answer> = Arc::new(answer);
        let shared = Arc::clone(&log);
        let tokens = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&tokens);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (log, seen) = (Arc::clone(&shared), Arc::clone(&seen));
                tokio::spawn(serve(stream, Arc::clone(&answer), log, seen));
            }
        });
        Self {
            address,
            log,
            tokens,
        }
    }

    /// The paths that were asked for since the last call.
    pub fn take_requests(&self) -> Vec<String> {
        std::mem::take(&mut self.log.lock().unwrap())
    }

    /// What the requests since the last call had in the header with the token.
    #[allow(dead_code)]
    pub fn take_tokens(&self) -> Vec<String> {
        std::mem::take(&mut self.tokens.lock().unwrap())
    }
}

async fn serve(
    stream: TcpStream,
    answer: Arc<Answer>,
    log: Arc<Mutex<Vec<String>>>,
    tokens: Arc<Mutex<Vec<String>>>,
) {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    let path = line
        .strip_prefix("GET ")
        .and_then(|l| l.split(' ').next())
        .unwrap()
        .to_owned();
    while !line.trim().is_empty() {
        line.clear();
        stream.read_line(&mut line).await.unwrap();
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("authorization")
        {
            tokens.lock().unwrap().push(value.trim().to_owned());
        }
    }
    let (status, body) = answer(&path);
    log.lock().unwrap().push(path);
    let head = format!(
        "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nlocation: /elsewhere\r\nconnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(&[head.as_bytes(), &body].concat())
        .await
        .unwrap();
}
