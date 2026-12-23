//! The relay as its clients see it.

use futures_util::{SinkExt, StreamExt};
use nex_relay::{room_of, serve, Limits, CLOSE_FULL, CLOSE_NOT_THERE, CLOSE_REPLACED, MAX_MESSAGE};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Error, Message};
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn relay(limits: Limits) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap();
    tokio::spawn(serve(l, limits));
    format!("ws://{at}/v1")
}

async fn open(address: String) -> Socket {
    connect_async(address).await.unwrap().0
}

async fn next(s: &mut Socket) -> Message {
    let m = tokio::time::timeout(Duration::from_secs(10), s.next());
    m.await.expect("something arrives").unwrap().unwrap()
}

async fn code(s: &mut Socket) -> u16 {
    match next(s).await {
        Message::Close(Some(f)) => f.code.into(),
        other => panic!("{other:?}"),
    }
}

async fn host(at: &str, key: [u8; 32]) -> Socket {
    let mut s = open(format!("{at}/host")).await;
    s.send(Message::Binary(key.to_vec().into())).await.unwrap();
    s
}

fn room(key: [u8; 32]) -> String {
    room_of(&key).iter().map(|b| format!("{b:02x}")).collect()
}

/// Takes the next guest.
async fn accept(at: &str, host: &mut Socket) -> Socket {
    let Message::Text(t) = next(host).await else {
        panic!("not a call");
    };
    let ticket = t.strip_prefix("guest ").unwrap().to_string();
    open(format!("{at}/accept/{ticket}")).await
}

#[tokio::test]
async fn messages_go_both_ways() {
    let at = relay(Limits::default()).await;
    let mut h = host(&at, [1; 32]).await;
    assert_eq!(next(&mut h).await, Message::Text("ready".into()));
    let mut g = open(format!("{at}/join/{}", room([1; 32]))).await;
    // what the guest says before it is taken is kept
    let hello = Message::Binary(b"hello".to_vec().into());
    g.send(hello.clone()).await.unwrap();
    let mut s = accept(&at, &mut h).await;
    assert_eq!(next(&mut s).await, hello);
    let most = Message::Binary(vec![7; MAX_MESSAGE].into());
    s.send(most.clone()).await.unwrap();
    assert_eq!(next(&mut g).await, most);
    // what was sent before the goodbye arrives
    s.send(hello.clone()).await.unwrap();
    s.close(None).await.unwrap();
    assert_eq!(next(&mut g).await, hello);
    assert!(matches!(next(&mut g).await, Message::Close(_)));
    // the session goes on without its connection to the relay's caller
    let mut g = open(format!("{at}/join/{}", room([1; 32]))).await;
    let mut s = accept(&at, &mut h).await;
    drop(h);
    g.send(hello.clone()).await.unwrap();
    assert_eq!(next(&mut s).await, hello);
}

#[tokio::test]
async fn who_does_not_belong_is_turned_away() {
    let limits = Limits {
        rooms: 1,
        guests: 1,
        patience: Duration::from_millis(500),
        ..Limits::default()
    };
    let at = relay(limits).await;
    let mut lost = open(format!("{at}/join/{}", room([1; 32]))).await;
    assert_eq!(code(&mut lost).await, CLOSE_NOT_THERE);
    let mut lost = open(format!("{at}/accept/{}", room([1; 32]))).await;
    assert_eq!(code(&mut lost).await, CLOSE_NOT_THERE);

    let mut old = host(&at, [1; 32]).await;
    next(&mut old).await;
    // the name of the room is no key to it, and there is no other room
    let mut thief = host(&at, std::array::from_fn(|i| room_of(&[1; 32])[i % 16])).await;
    assert_eq!(code(&mut thief).await, CLOSE_FULL);
    // the host comes back
    let mut h = host(&at, [1; 32]).await;
    assert_eq!(next(&mut h).await, Message::Text("ready".into()));
    assert_eq!(code(&mut old).await, CLOSE_REPLACED);

    let mut g = open(format!("{at}/join/{}", room([1; 32]))).await;
    let mut second = open(format!("{at}/join/{}", room([1; 32]))).await;
    assert_eq!(code(&mut second).await, CLOSE_FULL);
    // the host does not take the guest in time
    assert_eq!(code(&mut g).await, CLOSE_NOT_THERE);
    let mut late = accept(&at, &mut h).await;
    assert_eq!(code(&mut late).await, CLOSE_NOT_THERE);

    // the room closes with its host
    h.close(None).await.unwrap();
    while h.next().await.is_some() {}
    let mut g = open(format!("{at}/join/{}", room([1; 32]))).await;
    assert_eq!(code(&mut g).await, CLOSE_NOT_THERE);
}

#[tokio::test]
async fn one_address_does_not_take_everything() {
    let limits = Limits {
        per_address: 2,
        address_header: Some("X-Forwarded-For".into()),
        ..Limits::default()
    };
    let at = relay(limits).await;
    let from = |chain: &'static str| {
        let mut r = format!("{at}/host").into_client_request().unwrap();
        r.headers_mut()
            .insert("X-Forwarded-For", chain.parse().unwrap());
        connect_async(r)
    };
    let _a = from("192.0.2.1").await.unwrap();
    // what a client writes there itself does not count
    let _b = from("198.51.100.7, 192.0.2.1").await.unwrap();
    match from("203.0.113.9, 192.0.2.1").await {
        Err(Error::Http(r)) => assert_eq!(r.status(), 429),
        other => panic!("{other:?}"),
    }
    let _c = from("192.0.2.2").await.unwrap();
}

#[tokio::test]
async fn nobody_is_faster_than_allowed() {
    let limits = Limits {
        rate: 200_000,
        ..Limits::default()
    };
    let at = relay(limits).await;
    let mut h = host(&at, [1; 32]).await;
    next(&mut h).await;
    let mut g = open(format!("{at}/join/{}", room([1; 32]))).await;
    let mut s = accept(&at, &mut h).await;
    let start = Instant::now();
    for _ in 0..12 {
        g.send(Message::Binary(vec![0; 50_000].into()))
            .await
            .unwrap();
    }
    for _ in 0..12 {
        next(&mut s).await;
    }
    // 3 seconds' worth, of which one may come at once
    let took = start.elapsed().as_secs_f64();
    assert!((1.9..6.0).contains(&took), "{took}");
}

#[tokio::test]
async fn a_health_check_gets_an_answer() {
    let at = relay(Limits::default()).await;
    let at = at.trim_start_matches("ws://").trim_end_matches("/v1");
    let mut s = TcpStream::connect(at).await.unwrap();
    s.write_all(b"GET / HTTP/1.1\r\nHost: relay\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("NotepadEX relay"));
}
