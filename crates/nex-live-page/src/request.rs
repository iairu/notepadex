//! One request of a browser, read with limits: anybody on the network may
//! send them once phones are let in.

use std::io::{BufRead, Read};

/// The longest request line with its headers.
const LONGEST: u64 = 64 << 10;

#[derive(Debug, Default, Clone)]
pub struct Request {
    pub method: String,
    /// Without the query.
    pub path: String,
    pub query: String,
    headers: Vec<(String, String)>,
}

impl Request {
    /// None when it is not one, or too long.
    pub fn read(from: &mut impl BufRead) -> Option<Request> {
        let mut from = from.take(LONGEST);
        let mut line = String::new();
        from.read_line(&mut line).ok()?;
        let mut words = line.split_whitespace();
        let method = words.next()?.to_owned();
        let target = words.next()?;
        if !target.starts_with('/') {
            return None;
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let mut req = Request {
            method,
            path: path.to_owned(),
            query: query.to_owned(),
            headers: Vec::new(),
        };
        loop {
            let mut line = String::new();
            // without the empty line at the end it was cut off
            if from.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let line = line.trim_end();
            if line.is_empty() {
                return Some(req);
            }
            let (name, value) = line.split_once(':')?;
            req.headers
                .push((name.trim().to_owned(), value.trim().to_owned()));
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        let mut all = self.headers.iter();
        all.find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// A value of the query, decoded.
    pub fn value(&self, name: &str) -> Option<String> {
        let mut all = self.query.split('&').filter_map(|p| p.split_once('='));
        let (_, value) = all.find(|(n, _)| *n == name)?;
        crate::files::decode(value)
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        let mut all = self.header("cookie")?.split(';');
        all.find_map(|c| c.trim().split_once('=').filter(|(n, _)| *n == name))
            .map(|(_, v)| v)
    }
}
