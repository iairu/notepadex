use super::*;
use std::io::BufRead;
use std::time::Instant;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("nex-live-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("site/sub")).unwrap();
        let dir = Dir(dir.canonicalize().unwrap());
        dir.write("site/index.html", "<!doctype html><title>t</title><p>one");
        dir.write("site/style.css", "p { color: red }");
        dir.write("secret.txt", "secret");
        dir
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) {
        std::fs::write(self.0.join(name), text).unwrap();
    }

    fn serve(&self) -> Preview {
        Preview::start(&self.0.join("site"), None).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Answer {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Answer {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn ask(at: SocketAddr, method: &str, path: &str, headers: &str) -> Answer {
    let host = match headers.contains("Host:") {
        true => String::new(),
        false => format!("Host: {at}\r\n"),
    };
    let mut s = TcpStream::connect(at).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(s, "{method} {path} HTTP/1.1\r\n{host}{headers}\r\n").unwrap();
    let mut all = Vec::new();
    s.read_to_end(&mut all).unwrap();
    let end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&all[..end]).into_owned();
    Answer {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        head,
        body: all[end + 4..].to_vec(),
    }
}

/// The header with which a browser that opened the link shows itself.
fn cookie(door: &Door) -> String {
    format!("Cookie: a=b; {}={}\r\n", door.cookie(), door.key)
}

fn get(p: &Preview, path: &str) -> Answer {
    ask(p.here.at, "GET", path, &cookie(&p.here))
}

fn open(p: &Preview, name: &str, revision: u64, text: &str) {
    let text = text.to_owned();
    p.set_open(HashMap::from([(
        p.root().join(name),
        Text::new(revision, move || text),
    )]));
}

/// The files an open page is told about.
struct Listener(BufReader<TcpStream>);

impl Listener {
    fn new(door: &Door, since: Option<u64>) -> Listener {
        let mut s = TcpStream::connect(door.at).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let since = since.map(|s| format!("?since={s}")).unwrap_or_default();
        write!(
            s,
            "GET /__notepadex/events{since} HTTP/1.1\r\nHost: {}\r\n{}\r\n",
            door.at,
            cookie(door)
        )
        .unwrap();
        let mut l = Listener(BufReader::new(s));
        while l.line().unwrap() != "" {}
        l
    }

    fn line(&mut self) -> Option<String> {
        let mut line = String::new();
        match self.0.read_line(&mut line).unwrap() {
            0 => None,
            _ => Some(line.trim_end().to_owned()),
        }
    }

    fn next(&mut self) -> String {
        loop {
            if let Some(name) = self.line().expect("closed").strip_prefix("data: ") {
                return name.to_owned();
            }
        }
    }
}

fn until(what: &str, is: impl FnMut() -> bool) {
    until_within(10, what, is);
}

fn until_within(seconds: u64, what: &str, mut is: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !is() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_link_opens_a_page() {
    let dir = Dir::new("link");
    let p = dir.serve();
    assert!(p.here.at.ip().is_loopback());
    let link = p.link("a b.html");
    let path = link.strip_prefix(&format!("http://{}", p.here.at)).unwrap();
    let a = ask(p.here.at, "GET", path, "");
    assert_eq!(a.status, 303);
    assert!(a.head.contains("Location: /a%20b.html\r\n"), "{}", a.head);
    let set = format!("Set-Cookie: {}={};", p.here.cookie(), p.here.key);
    assert!(a.head.contains(&set), "{}", a.head);
    assert!(a.head.contains("HttpOnly; SameSite=Lax"), "{}", a.head);
    // it leads nowhere else
    for page in [
        "//evil.example/",
        "%2F%2Fevil.example",
        "x%0D%0ASet-Cookie:a",
    ] {
        let path = format!("/__notepadex/open?key={}&page={page}", p.here.key);
        let a = ask(p.here.at, "GET", &path, "");
        let place = a.head.split("Location: ").nth(1).unwrap();
        assert!(!place.starts_with("//"), "{}", a.head);
        assert_eq!(a.head.matches("\r\nSet-Cookie").count(), 1, "{}", a.head);
    }
}

#[test]
fn nobody_gets_in_without_the_key() {
    let dir = Dir::new("key");
    let p = dir.serve();
    let good = cookie(&p.here);
    let refused = |path: &str, headers: &str| {
        let a = ask(p.here.at, "GET", path, headers);
        assert_eq!(a.status, 403, "{path} {headers}");
        assert!(!a.text().contains("one"), "{path} {headers}");
    };
    for path in [
        "/",
        "/style.css",
        "/nothing",
        "/__notepadex/live.js",
        "/__notepadex/events",
        "/__notepadex/open?page=index.html",
        "/__notepadex/open?key=&page=index.html",
        "/__notepadex/open?key=nope&page=index.html",
    ] {
        refused(path, "");
        refused(path, &format!("Cookie: {}=nope\r\n", p.here.cookie()));
        // a name of the web that leads here
        refused(path, &format!("Host: evil.example\r\n{good}"));
    }
    // what other sites load, also those on another port of this computer
    for site in ["cross-site", "same-site"] {
        let site = format!("{good}Sec-Fetch-Site: {site}\r\n");
        refused("/style.css", &site);
        refused(
            "/",
            &format!("{site}Sec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: iframe\r\n"),
        );
        let link = format!("{site}Sec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: document\r\n");
        assert_eq!(ask(p.here.at, "GET", "/", &link).status, 200);
    }
    let own = format!("{good}Sec-Fetch-Site: same-origin\r\n");
    assert_eq!(ask(p.here.at, "GET", "/style.css", &own).status, 200);
    assert_eq!(ask(p.here.at, "POST", "/", &good).status, 405);
}

#[test]
fn only_the_folder_is_served() {
    let dir = Dir::new("folder");
    dir.write("site/.env", "KEY=1");
    std::fs::create_dir_all(dir.0.join("site/.git")).unwrap();
    dir.write("site/.git/config", "x");
    dir.write("site/sub/index.html", "sub");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.0.join("secret.txt"), dir.0.join("site/link.txt")).unwrap();
        std::os::unix::fs::symlink(&dir.0, dir.0.join("site/up")).unwrap();
        std::os::unix::fs::symlink(dir.0.join("site/.env"), dir.0.join("site/env")).unwrap();
    }
    let p = dir.serve();
    for path in [
        "/../secret.txt",
        "/sub/../../secret.txt",
        "/%2e%2e/secret.txt",
        "/..%2fsecret.txt",
        "/..%5csecret.txt",
        "/.env",
        "/%2eenv",
        "/.git/config",
        "/link.txt",
        "/up/secret.txt",
        "/env",
        "/style.css::$DATA",
        "/C:/Windows/win.ini",
        "/%00",
    ] {
        let a = get(&p, path);
        assert_eq!(a.status, 404, "{path}");
        assert!(!a.text().contains("secret") && !a.text().contains("KEY"));
    }
    assert!(get(&p, "/").text().ends_with("<p>one"));
    // links on the page of a folder need the slash
    let a = get(&p, "/sub");
    assert_eq!(a.status, 302);
    assert!(a.head.contains("Location: /sub/\r\n"), "{}", a.head);
    assert!(get(&p, "/sub/").text().ends_with("sub"));
    // no lists of files
    std::fs::remove_file(dir.0.join("site/sub/index.html")).unwrap();
    assert_eq!(get(&p, "/sub/").status, 404);
    assert_eq!(p.name_of(&dir.0.join("site/sub")).unwrap(), "sub");
    assert_eq!(p.name_of(&dir.0.join("secret.txt")), None);
}

#[test]
fn files_have_their_types() {
    let dir = Dir::new("types");
    dir.write("site/latin.html", b"<!-- \xe9 --><html><head><p>\xe9");
    dir.write("site/wide.html", b"\xff\xfeh\0i\0");
    dir.write("site/film.mp4", b"0123456789");
    let p = dir.serve();
    let a = get(&p, "/style.css");
    assert!(a.head.contains("Content-Type: text/css; charset=utf-8\r\n"));
    assert_eq!(a.text(), "p { color: red }");
    // the page names its character set, or the browser guesses
    let a = get(&p, "/latin.html");
    assert!(a.head.contains("Content-Type: text/html\r\n"), "{}", a.head);
    assert!(a.body.starts_with(b"<!-- \xe9 --><html><head><script src="));
    assert!(a.body.ends_with(b"async></script><p>\xe9"));
    assert!(get(&p, "/wide.html").text().ends_with("hi"));
    // films are asked for in parts
    let part = |r: &str| {
        let headers = format!("{}Range: bytes={r}\r\n", cookie(&p.here));
        ask(p.here.at, "GET", "/film.mp4", &headers)
    };
    let a = part("2-4");
    assert_eq!((a.status, a.text().as_str()), (206, "234"));
    assert!(a.head.contains("Content-Range: bytes 2-4/10\r\n"));
    assert_eq!(part("7-").text(), "789");
    assert_eq!(part("-2").text(), "89");
    assert_eq!(part("20-").status, 200);
    let a = ask(p.here.at, "HEAD", "/film.mp4", &cookie(&p.here));
    assert!(a.head.contains("Content-Length: 10") && a.body.is_empty());
}

#[test]
fn pages_are_told_what_changes() {
    let dir = Dir::new("changes");
    let p = dir.serve();
    let page = get(&p, "/").text();
    let since = page.split("data-notepadex=\"").nth(1).unwrap();
    let since: u64 = since.split('"').next().unwrap().parse().unwrap();
    get(&p, "/style.css");
    // before the page listens
    open(&p, "style.css", 1, "p { color: blue }");
    until("noticed", || p.shared.state().version > since);
    let mut l = Listener::new(&p.here, Some(since));
    assert_eq!(l.next(), "style.css");
    assert_eq!(p.viewers(), (1, 0));
    assert_eq!(get(&p, "/style.css").text(), "p { color: blue }");
    // saved as it is in the editor: nothing changes in the browser
    dir.write("site/style.css", "p { color: blue }");
    p.set_open(HashMap::new());
    open(&p, "index.html", 2, "<p>two");
    assert_eq!(l.next(), "index.html");
    assert!(get(&p, "/").text().ends_with("<p>two"));
    // by another program, and a file that was not there
    assert_eq!(get(&p, "/sub/new.js").status, 404);
    assert_eq!(p.missing(), ["/sub/new.js"]);
    dir.write("site/sub/new.js", "1");
    assert_eq!(l.next(), "sub/new.js");
    assert_eq!(get(&p, "/sub/new.js").text(), "1");
    assert!(p.missing().is_empty());
    drop(l);
    // The server finds out when it writes, every 5 seconds. Windows may only
    // tell it at the second time.
    until_within(20, "the page is gone", || p.viewers() == (0, 0));
}

#[test]
fn phones_only_when_they_are_let_in() {
    let dir = Dir::new("phones");
    let mut p = dir.serve();
    assert_eq!(p.phone_link("index.html"), None);
    assert!(p.let_phones_in(Ipv4Addr::new(8, 8, 8, 8)).is_err());
    p.let_phones_in(Ipv4Addr::LOCALHOST).unwrap();
    let door = p.phones.clone().unwrap();
    assert_ne!(door.key, p.here.key);
    assert_eq!(ask(door.at, "GET", "/", &cookie(&p.here)).status, 403);
    assert_eq!(ask(door.at, "GET", "/", &cookie(&door)).status, 200);
    let mut l = Listener::new(&door, None);
    until("listens", || p.viewers() == (0, 1));
    p.keep_phones_out();
    while l.line().is_some() {}
    until("closed", || TcpStream::connect(door.at).is_err());
    assert_eq!(p.phone_link("index.html"), None);
    assert_eq!(get(&p, "/").status, 200);
}

#[test]
fn it_ends_and_goes_on() {
    let dir = Dir::new("ends");
    let p = dir.serve();
    let (at, again, key) = (p.here.at, p.again(), cookie(&p.here));
    let weak = Arc::downgrade(&p.shared);
    let mut l = Listener::new(&p.here, None);
    drop(p);
    while l.line().is_some() {}
    until("closed", || TcpStream::connect(at).is_err());
    until("all threads end", || weak.upgrade().is_none());
    let p = Preview::start(&dir.0.join("site"), Some(again)).unwrap();
    assert_eq!(p.here.at, at);
    assert_eq!(ask(at, "GET", "/", &key).status, 200);
}

#[test]
fn private_addresses() {
    for (ip, private) in [
        ("192.168.1.7", true),
        ("10.0.0.1", true),
        ("172.20.0.1", true),
        ("100.72.0.1", true),
        ("169.254.3.4", true),
        ("100.128.0.1", false),
        ("93.184.216.34", false),
        ("2001:db8::1", false),
    ] {
        assert_eq!(is_private(ip.parse().unwrap()), private, "{ip}");
    }
}
