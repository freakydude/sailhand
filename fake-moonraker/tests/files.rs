//! G-code downloads over HTTP, as the running Fake-Moonraker serves them.

use fake_moonraker::access::AccessConfig;
use fake_moonraker::server::{Fake, ServerConfig, serve};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const BENCHY: &str = "/server/files/gcodes/benchy.gcode";

struct Response {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|line| {
            let (header, value) = line.split_once(':')?;
            header.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

async fn start_server(config: ServerConfig) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(serve(listener, config));
    address
}

async fn get(address: SocketAddr, path: &str, headers: &[&str]) -> Response {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let headers: String = headers.iter().map(|header| format!("{header}\r\n")).collect();
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{headers}Connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let body_start = response.windows(4).position(|window| window == b"\r\n\r\n").unwrap() + 4;
    let head = String::from_utf8_lossy(&response[..body_start]).into_owned();
    let status = head.split_ascii_whitespace().nth(1).unwrap().parse().unwrap();
    Response { status, head, body: response.split_off(body_start) }
}

async fn whole_file(address: SocketAddr) -> Vec<u8> {
    let response = get(address, BENCHY, &[]).await;
    assert_eq!(response.status, 200, "{}", response.head);
    response.body
}

#[tokio::test]
async fn a_file_is_served_as_its_text() {
    let address = start_server(ServerConfig::default()).await;

    let text = whole_file(address).await;
    let missing = get(address, "/server/files/gcodes/missing.gcode", &[]).await;

    assert!(text.starts_with(b"; HEADER_BLOCK_START"));
    assert_eq!(missing.status, 404);
}

#[tokio::test]
async fn a_range_at_the_start_and_in_the_middle_is_answered_with_that_part() {
    let address = start_server(ServerConfig::default()).await;
    let text = whole_file(address).await;
    let size = text.len();

    let start = get(address, BENCHY, &["Range: bytes=0-99"]).await;
    let middle = get(address, BENCHY, &["Range: bytes=1000-1999"]).await;

    assert_eq!((start.status, start.body.as_slice()), (206, &text[..100]));
    assert_eq!(start.header("content-range"), Some(format!("bytes 0-99/{size}").as_str()));
    assert_eq!((middle.status, middle.body.as_slice()), (206, &text[1000..2000]));
    assert_eq!(middle.header("content-range"), Some(format!("bytes 1000-1999/{size}").as_str()));
}

#[tokio::test]
async fn a_range_past_the_end_is_refused_and_one_reaching_beyond_it_is_cut() {
    let address = start_server(ServerConfig::default()).await;
    let text = whole_file(address).await;
    let size = text.len();

    let past = get(address, BENCHY, &[&format!("Range: bytes={size}-{}", size + 99)]).await;
    let last = get(address, BENCHY, &[&format!("Range: bytes={}-{}", size - 10, size + 99)]).await;
    let everything = get(address, BENCHY, &["Range: bytes=0-999999999"]).await;

    assert_eq!(past.status, 416);
    assert_eq!(past.header("content-range"), Some(format!("bytes */{size}").as_str()));
    assert_eq!((last.status, last.body.as_slice()), (206, &text[size - 10..]));
    // Tornado answers a range that is the whole file with 200.
    assert_eq!((everything.status, everything.body.len()), (200, size));
}

#[tokio::test]
async fn the_server_can_be_told_to_ignore_ranges() {
    let address = start_server(ServerConfig { ignore_ranges: true, ..ServerConfig::default() }).await;
    let text = whole_file(address).await;

    let response = get(address, BENCHY, &["Range: bytes=0-99"]).await;
    let past = get(address, BENCHY, &[&format!("Range: bytes={}-", text.len())]).await;

    assert_eq!((response.status, response.body.len()), (200, text.len()));
    assert_eq!(response.header("content-range"), None);
    assert_eq!(past.status, 200);
}

#[tokio::test]
async fn a_download_needs_a_token_or_the_api_key_like_a_thumbnail() {
    let access = Some(AccessConfig::new("test", "secret"));
    let address = start_server(ServerConfig { access, ..ServerConfig::default() }).await;
    let api_key = format!("X-Api-Key: {}", AccessConfig::API_KEY);

    let anonymous = get(address, BENCHY, &["Range: bytes=0-9"]).await;
    let wrong_token = get(address, &format!("{BENCHY}?token=nope"), &[]).await;
    let keyed = get(address, BENCHY, &["Range: bytes=0-9", &api_key]).await;

    assert_eq!(anonymous.status, 401);
    assert_eq!(wrong_token.status, 401);
    assert_eq!((keyed.status, keyed.body.len()), (206, 10));
}

async fn start_fake() -> (SocketAddr, Fake) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let fake = Fake::new(ServerConfig::default());
    tokio::spawn(fake.clone().serve(listener));
    (address, fake)
}

#[tokio::test]
async fn an_answer_told_to_break_off_ends_early() {
    let (address, fake) = start_fake().await;
    fake.cut_next_download(1000);

    let cut = get(address, BENCHY, &["Range: bytes=0-9999"]).await;
    let next = get(address, BENCHY, &["Range: bytes=0-9999"]).await;

    assert_eq!((cut.status, cut.header("content-length"), cut.body.len()), (206, Some("10000"), 1000));
    assert_eq!((next.status, next.body.len()), (206, 10000));
    let ranges: Vec<Option<String>> = fake.downloads().into_iter().map(|download| download.range).collect();
    assert_eq!(ranges, vec![Some("bytes=0-9999".to_owned()); 2]);
}

#[tokio::test]
async fn a_file_uploaded_again_has_the_new_content() {
    let (address, fake) = start_fake().await;
    let cube = get(address, "/server/files/gcodes/calibration_cube.gcode", &[]).await;

    fake.rewrite_file("benchy.gcode", "calibration_cube.gcode");

    assert_eq!(whole_file(address).await, cube.body);
}
