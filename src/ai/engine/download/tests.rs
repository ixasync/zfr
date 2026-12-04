use super::*;
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
};

#[test]
fn hub_endpoint_keeps_repository_and_revision_path() -> Result<()> {
    let source = "Qwen/model/resolve/revision/weights.gguf";
    assert_eq!(
        hub_url("https://mirror.example/hub/", source)?,
        "https://mirror.example/hub/Qwen/model/resolve/revision/weights.gguf"
    );
    Ok(())
}

fn server(responses: Vec<&'static str>) -> io::Result<(String, thread::JoinHandle<Vec<String>>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/file", listener.local_addr()?);
    let worker = thread::spawn(move || {
        let mut ranges = Vec::new();
        for response in responses {
            let (mut socket, _) = listener.accept().unwrap();
            let mut range = String::new();
            for line in BufReader::new(&socket).lines() {
                let line = line.unwrap().to_lowercase();
                if line.is_empty() {
                    break;
                }
                if line.starts_with("range:") {
                    range = line;
                }
            }
            ranges.push(range);
            socket.write_all(response.as_bytes()).unwrap();
        }
        ranges
    });
    Ok((url, worker))
}

#[test]
fn resumes_interrupted_download_on_the_next_invocation() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dest = tmp.path().join("weights");
    let sha = format!("{:x}", Sha256::digest(b"abcdef"));
    let (url, log) = server(vec![
        "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabc",
        "HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\nConnection: close\r\n\r\ndef",
    ])?;
    let urls = [url];
    let fetch_once = || fetch(&dest, &urls, &sha, 6, "test", &mut Progress::default());
    assert!(fetch_once().unwrap_err().is::<Offline>());
    assert!(!dest.exists());
    fetch_once()?;
    assert_eq!(log.join().unwrap(), ["", "range: bytes=3-"]);
    assert_eq!(fs::read(dest)?.as_slice(), b"abcdef");
    Ok(())
}

#[test]
fn rejects_corruption_and_restarts_if_the_mirror_cannot_resume() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dest = tmp.path().join("weights");
    let sha = format!("{:x}", Sha256::digest(b"abcdef"));
    let (bad, bad_log) = server(vec!["HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nbroken"])?;
    let err = fetch(&dest, &[bad], &sha, 6, "test", &mut Progress::default()).unwrap_err();
    assert!(!err.is::<Offline>() && !dest.exists());
    bad_log.join().unwrap();
    fs::write(tmp.path().join(format!("{sha}.part")), b"abc")?;
    let (missing, log1) = server(vec!["HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"])?;
    let (good, log2) = server(vec![
        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nabcdef",
    ])?;
    fetch(
        &dest,
        &[missing, good],
        &sha,
        6,
        "test",
        &mut Progress::default(),
    )?;
    assert_eq!(log1.join().unwrap(), ["range: bytes=3-"]);
    assert_eq!(log2.join().unwrap(), ["range: bytes=3-", ""]);
    assert_eq!(fs::read(dest)?.as_slice(), b"abcdef");
    Ok(())
}
