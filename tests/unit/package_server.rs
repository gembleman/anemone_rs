use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use zip::write::SimpleFileOptions;

use crate::update::sha256;

pub(crate) fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, body) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(body).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

pub(crate) struct Server {
    pub(crate) address: String,
    pub(crate) sha256: String,
    stop: Arc<AtomicBool>,
}

impl Server {
    pub(crate) fn start(package: Vec<u8>, sha256: String, missing: bool, stall: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                let body = package.as_slice();
                let status = if missing { "404 Not Found" } else { "200 OK" };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                if stall {
                    let _ = stream.write_all(&body[..body.len() / 2]);
                    while !stopped.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    return;
                }
                let _ = stream.write_all(body);
            }
        });
        Self {
            address,
            sha256,
            stop,
        }
    }

    pub(crate) fn serving(package: Vec<u8>) -> Self {
        let sha256 = sha256::digest(&package).to_string();
        Self::start(package, sha256, false, false)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.address.trim_start_matches("http://"));
    }
}
