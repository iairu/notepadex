//! `{{variables}}`: of the file (`@name = value`), of the environment,
//! of the system (`{{$uuid}}`) and of earlier responses.

use crate::Exchange;
use base64::Engine;
use serde_json::Value;

/// What variables need from the machine.
pub trait Host {
    /// Unix time in milliseconds.
    fn now_ms(&self) -> i64;
    /// Seconds the local time is ahead of UTC.
    fn utc_offset(&self) -> i64;
    fn random(&self, buf: &mut [u8]);
    /// `{{$processEnv NAME}}`.
    fn process_env(&self, name: &str) -> Option<String>;
    /// `{{$dotenv NAME}}`: from the `.env` file nearest to the document.
    fn dotenv(&self, name: &str) -> Option<String>;
    /// A file named in a body, relative to the document.
    fn read(&self, path: &str) -> Result<Vec<u8>, String>;
}

/// A variable of an environment.
#[derive(Debug, Clone, PartialEq)]
pub struct Var {
    pub name: String,
    pub value: String,
    /// From `http-client.private.env.json`: never written to the history.
    pub private: bool,
}

/// The environments of `http-client.env.json` and
/// `http-client.private.env.json`:
/// `{"dev": {"host": "…"}, "$shared": {…}}`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Environments {
    all: Vec<(String, Vec<Var>)>,
}

/// The variables of every environment.
pub const SHARED: &str = "$shared";

impl Environments {
    /// Adds a file's environments; its values replace earlier ones.
    pub fn add(&mut self, json: &str, private: bool) -> Result<(), String> {
        let value: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let Value::Object(envs) = value else {
            return Err("an object with an object for each environment is expected".into());
        };
        for (env, vars) in envs {
            let Value::Object(vars) = vars else {
                continue;
            };
            let at = match self.all.iter().position(|(n, _)| *n == env) {
                Some(i) => i,
                None => {
                    self.all.push((env, Vec::new()));
                    self.all.len() - 1
                }
            };
            let list = &mut self.all[at].1;
            for (name, value) in vars {
                let value = match value {
                    Value::String(s) => s,
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    // JetBrains' "Security" and "SSLConfiguration"
                    _ => continue,
                };
                list.retain(|v| v.name != name);
                list.push(Var {
                    name,
                    value,
                    private,
                });
            }
        }
        Ok(())
    }

    /// The environments to choose from.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.all
            .iter()
            .map(|(n, _)| n.as_str())
            .filter(|n| *n != SHARED)
    }

    /// The variables of `env` (`None`: only the shared ones).
    pub fn variables(&self, env: Option<&str>) -> Vec<Var> {
        let of = |name: &str| {
            self.all
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        let mut out = env.map(of).unwrap_or_default();
        for v in of(SHARED) {
            if !out.iter().any(|o| o.name == v.name) {
                out.push(v);
            }
        }
        out
    }
}

/// Where the variables of a request come from.
pub struct Scope<'a> {
    /// What scripts set (`request.variables`, then `client.global`):
    /// before all others.
    pub script: &'a [(String, Value)],
    pub file: &'a [(String, String)],
    pub env: &'a [Var],
    /// The last exchange of a named request.
    pub exchange: &'a dyn Fn(&str) -> Option<Exchange>,
    /// Whether the file has a request of that name.
    pub is_request: &'a dyn Fn(&str) -> bool,
    pub host: &'a dyn Host,
    /// Leaves secrets as `{{name}}`: private variables, those of the
    /// process and `.env`, what scripts set and what earlier responses
    /// said.
    pub mask: bool,
}

impl Scope<'_> {
    /// `text` with its variables filled in.
    pub fn resolve(&self, text: &str) -> Result<String, String> {
        self.expand(text, &mut Vec::new())
    }

    fn expand(&self, text: &str, inside: &mut Vec<String>) -> Result<String, String> {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(a) = rest.find("{{") {
            let Some(len) = rest[a + 2..].find("}}") else {
                break;
            };
            let name = &rest[a + 2..a + 2 + len];
            // a "{{" of JSON: {"a":{"b":{{x}}}} starts at the last one
            let extra = name.rfind("{{").map_or(0, |i| i + 2);
            let extra = extra + (name[extra..].len() - name[extra..].trim_start_matches('{').len());
            out.push_str(&rest[..a + extra]);
            let name = &name[extra..];
            if name.contains('\n') {
                out.push_str("{{");
                out.push_str(name);
                out.push_str("}}");
            } else {
                out.push_str(&self.value(name.trim(), inside)?);
            }
            rest = &rest[a + 2 + len + 2..];
        }
        out.push_str(rest);
        Ok(out)
    }

    fn value(&self, name: &str, inside: &mut Vec<String>) -> Result<String, String> {
        let masked = || Ok(format!("{{{{{name}}}}}"));
        if let Some(system) = name.strip_prefix('$') {
            if self.mask {
                return masked();
            }
            return self.system(system);
        }
        if let Some((request, path)) = name.split_once('.') {
            if path.starts_with("response.") || path.starts_with("request.") {
                if self.mask {
                    return masked();
                }
                return self.exchanged(request, path);
            }
        }
        if let Some((_, v)) = self.script.iter().find(|(n, _)| n == name) {
            if self.mask {
                return masked();
            }
            return Ok(match v {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            });
        }
        let (value, private) = match self.file.iter().rev().find(|(n, _)| n == name) {
            Some((_, v)) => (v.as_str(), false),
            None => match self.env.iter().find(|v| v.name == name) {
                Some(v) => (v.value.as_str(), v.private),
                None if self.mask => return masked(),
                None => {
                    return Err(format!(
                        "The variable {{{{{name}}}}} has no value: define it with \"@{name} = …\" in the file, or in the environment."
                    ))
                }
            },
        };
        if private && self.mask {
            return masked();
        }
        if inside.iter().any(|n| n == name) {
            return Err(format!("The variable {{{{{name}}}}} is defined by itself."));
        }
        inside.push(name.to_string());
        let out = self.expand(value, inside);
        inside.pop();
        out
    }

    fn system(&self, call: &str) -> Result<String, String> {
        let bad = |why: &str| Err(format!("{{{{${call}}}}}: {why}"));
        if let Some(name) = call.strip_prefix("env.") {
            return match self.host.process_env(name) {
                Some(v) => Ok(v),
                None => bad("the environment variable is not set"),
            };
        }
        let mut words = words(call).into_iter();
        let name = words.next().unwrap_or_default();
        let args: Vec<String> = words.collect();
        // "$timestamp -1 d": an offset
        let moved = |args: &[String]| -> Option<i64> {
            let now = self.host.now_ms();
            match args {
                [] => Some(now),
                [n, unit] => crate::time::shift(now, n.parse().ok()?, unit),
                _ => None,
            }
        };
        const OFFSET: &str = "an offset is a number and a unit, such as -1 d (y M w d h m s ms)";
        match name.as_str() {
            "guid" | "uuid" | "random.uuid" => {
                let mut b = [0u8; 16];
                self.host.random(&mut b);
                b[6] = b[6] & 0x0f | 0x40;
                b[8] = b[8] & 0x3f | 0x80;
                let h: String = b.iter().map(|b| format!("{b:02x}")).collect();
                Ok(format!(
                    "{}-{}-{}-{}-{}",
                    &h[..8],
                    &h[8..12],
                    &h[12..16],
                    &h[16..20],
                    &h[20..]
                ))
            }
            "randomInt" | "random.integer" => {
                let range = match args.as_slice() {
                    [] => Some((0, 1000)),
                    [a, b] => a.parse::<i64>().ok().zip(b.parse::<i64>().ok()),
                    _ => None,
                };
                let Some((min, max)) = range.filter(|(a, b)| a < b) else {
                    return bad(
                        "write the least and the greatest number, such as $randomInt 1 100",
                    );
                };
                let mut b = [0u8; 8];
                self.host.random(&mut b);
                let span = max.abs_diff(min);
                Ok((i128::from(min) + i128::from(u64::from_le_bytes(b) % span)).to_string())
            }
            "timestamp" => match moved(&args) {
                Some(t) => Ok(t.div_euclid(1000).to_string()),
                None => bad(OFFSET),
            },
            "isoTimestamp" => match moved(&args) {
                Some(t) => Ok(crate::time::format(t, 0, "iso8601")),
                None => bad(OFFSET),
            },
            "datetime" | "localDatetime" => {
                let Some((pattern, offset)) = args.split_first() else {
                    return bad("write rfc1123, iso8601 or a pattern such as \"YYYY-MM-DD\"");
                };
                let zone = if name == "datetime" {
                    0
                } else {
                    self.host.utc_offset()
                };
                match moved(offset) {
                    Some(t) => Ok(crate::time::format(t, zone, pattern)),
                    None => bad(OFFSET),
                }
            }
            "processEnv" | "dotenv" => {
                let Some(var) = args.first() else {
                    return bad("write the name of the variable");
                };
                let (found, place) = if name == "dotenv" {
                    (
                        self.host.dotenv(var),
                        "no .env file beside the document has it",
                    )
                } else {
                    (
                        self.host.process_env(var),
                        "the environment variable is not set",
                    )
                };
                match found {
                    Some(v) => Ok(v),
                    None => bad(place),
                }
            }
            _ => bad("there is no such system variable"),
        }
    }

    /// `login.response.body.$.token`, `login.response.headers.Location`.
    fn exchanged(&self, request: &str, path: &str) -> Result<String, String> {
        let whole = format!("{{{{{request}.{path}}}}}");
        let Some(x) = (self.exchange)(request) else {
            return Err(if (self.is_request)(request) {
                format!("Send the request \"{request}\" first: {whole} needs its response.")
            } else {
                format!("{whole}: no request is named \"{request}\" (# @name {request}).")
            });
        };
        let (side, rest) = path.split_once('.').unwrap_or((path, ""));
        let (part, rest) = rest.split_once('.').unwrap_or((rest, ""));
        let request_side = side == "request";
        let headers = if request_side {
            &x.request.headers
        } else {
            &x.response.headers
        };
        match part {
            "headers" => crate::header(headers, rest)
                .map(str::to_string)
                .ok_or_else(|| format!("{whole}: there is no such header.")),
            "body" => {
                let text = if request_side {
                    String::from_utf8_lossy(&x.request.body).into_owned()
                } else {
                    x.response.text()
                };
                if rest.is_empty() || rest == "*" {
                    return Ok(text);
                }
                let json: Value = serde_json::from_str(&text)
                    .map_err(|_| format!("{whole}: the body is not JSON."))?;
                match json_path(&json, rest) {
                    Some(Value::String(s)) => Ok(s.clone()),
                    Some(v) => Ok(v.to_string()),
                    None => Err(format!("{whole}: the body has nothing there.")),
                }
            }
            _ => Err(format!("{whole}: write body or headers after {side}.")),
        }
    }
}

/// Words with spaces between, `"quoted ones"` and `'these'` whole.
fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = s.chars().peekable();
    while let Some(&c) = it.peek() {
        if c.is_whitespace() {
            it.next();
            continue;
        }
        let quote = (c == '"' || c == '\'').then_some(c);
        if quote.is_some() {
            it.next();
        }
        let mut w = String::new();
        for c in it.by_ref() {
            match quote {
                Some(q) if c == q => break,
                None if c.is_whitespace() => break,
                _ => w.push(c),
            }
        }
        out.push(w);
    }
    out
}

/// A plain JSONPath: `$.items[0].name`, `$['a b']`, `items[-1]`.
pub fn json_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let mut v = value;
    let mut rest = path.strip_prefix('$').unwrap_or(path);
    let mut first = true;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('[') {
            let quote = r.chars().next().filter(|c| *c == '"' || *c == '\'');
            if let Some(q) = quote {
                let (key, after) = r[1..].split_once(q)?;
                v = v.get(key)?;
                rest = after.strip_prefix(']')?;
            } else {
                let (n, after) = r.split_once(']')?;
                let n: i64 = n.trim().parse().ok()?;
                let list = v.as_array()?;
                let i = if n < 0 { n + list.len() as i64 } else { n };
                v = list.get(usize::try_from(i).ok()?)?;
                rest = after;
            }
        } else {
            let r = match rest.strip_prefix('.') {
                Some(r) => r,
                None if first => rest,
                None => return None,
            };
            let end = r.find(['.', '[']).unwrap_or(r.len());
            v = v.get(&r[..end])?;
            rest = &r[end..];
        }
        first = false;
    }
    Some(v)
}

/// `Basic user:password` and `Basic user password` as servers want it.
pub fn authorization(value: &str) -> String {
    let Some((scheme, rest)) = value.split_once(char::is_whitespace) else {
        return value.to_string();
    };
    let rest = rest.trim();
    if !scheme.eq_ignore_ascii_case("basic") {
        return value.to_string();
    }
    let pair = match rest.split_once(char::is_whitespace) {
        Some((user, password)) if !user.contains(':') => format!("{user}:{}", password.trim()),
        _ if rest.contains(':') => rest.to_string(),
        // already in Base64
        _ => return value.to_string(),
    };
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(pair)
    )
}

/// `NAME` in the text of a `.env` file.
pub fn dotenv(text: &str, name: &str) -> Option<String> {
    text.lines().rev().find_map(|l| {
        let l = l.trim();
        let (n, v) = l.strip_prefix("export ").unwrap_or(l).split_once('=')?;
        if n.trim() != name {
            return None;
        }
        let v = v.trim();
        for q in ['"', '\''] {
            if let Some((inner, _)) = v.strip_prefix(q).and_then(|r| r.split_once(q)) {
                return Some(inner.to_string());
            }
        }
        Some(v.split(" #").next().unwrap_or(v).trim_end().to_string())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Prepared, Response};

    pub struct Fixed;
    impl Host for Fixed {
        fn now_ms(&self) -> i64 {
            1_709_210_096_007
        }
        fn utc_offset(&self) -> i64 {
            3600
        }
        fn random(&self, buf: &mut [u8]) {
            buf.fill(0xab);
        }
        fn process_env(&self, name: &str) -> Option<String> {
            (name == "KEY").then(|| "sesame".into())
        }
        fn dotenv(&self, name: &str) -> Option<String> {
            super::dotenv("A=1\nexport B=\"two # 2\" # x\nC=3 # three\n", name)
        }
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            match path {
                "a.txt" => Ok(b"file {{host}}".to_vec()),
                "bin" => Ok(vec![0, 255, 1]),
                _ => Err(format!("{path}: not found")),
            }
        }
    }

    fn login(name: &str) -> Option<Exchange> {
        (name == "login").then(|| Exchange {
            request: Prepared {
                body: b"{\"user\":\"me\"}".to_vec(),
                ..Default::default()
            },
            response: Response {
                headers: vec![("X-Id".into(), "7".into())],
                body: br#"{"token":"t1","items":[{"id":1},{"id":22}],"a b":true}"#.to_vec(),
                ..Default::default()
            },
        })
    }

    fn list(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    pub fn with<T>(file: &[(&str, &str)], mask: bool, f: impl FnOnce(&Scope) -> T) -> T {
        let mut envs = Environments::default();
        envs.add(
            r#"{"dev":{"port":80,"name":"dev"},"$shared":{"name":"all","all":"yes"},"prod":{}}"#,
            false,
        )
        .unwrap();
        envs.add(r#"{"dev":{"pass":"secret","port":81}}"#, true)
            .unwrap();
        assert_eq!(envs.names().collect::<Vec<_>>(), ["dev", "prod"]);
        assert_eq!(envs.variables(Some("prod")).len(), 2);
        f(&Scope {
            script: &[],
            file: &list(file),
            env: &envs.variables(Some("dev")),
            exchange: &login,
            is_request: &|n| n == "other",
            host: &Fixed,
            mask,
        })
    }

    #[test]
    fn variables_of_file_and_environment() {
        let file = [
            ("host", "http://x:{{port}}"),
            ("api", "{{host}}/api"),
            ("loop", "{{pool}}"),
            ("pool", "{{loop}}"),
        ];
        with(&file, false, |s| {
            assert_eq!(
                s.resolve("{{ api }}/{{name}}").unwrap(),
                "http://x:81/api/dev"
            );
            assert_eq!(s.resolve("{{all}} {{pass}}").unwrap(), "yes secret");
            assert_eq!(s.resolve("{\"a\":{{{port}}}").unwrap(), "{\"a\":{81}");
            assert_eq!(s.resolve("no {{ end").unwrap(), "no {{ end");
            assert!(s.resolve("{{loop}}").unwrap_err().contains("itself"));
            assert!(s.resolve("{{nope}}").unwrap_err().contains("nope"));
        });
        with(&file, true, |s| {
            assert_eq!(
                s.resolve("{{api}}?k={{pass}}&n={{name}}&t={{login.response.body.$.token}}&u={{$uuid}}")
                    .unwrap(),
                "http://x:{{port}}/api?k={{pass}}&n=dev&t={{login.response.body.$.token}}&u={{$uuid}}"
            );
        });
    }

    #[test]
    fn system_variables() {
        with(&[], false, |s| {
            let r = |t: &str| s.resolve(t).unwrap();
            assert_eq!(r("{{$uuid}}"), "abababab-abab-4bab-abab-abababababab");
            assert_eq!(r("{{$timestamp}}"), "1709210096");
            assert_eq!(r("{{$timestamp -1 m}}"), "1709210036");
            assert_eq!(r("{{$datetime iso8601 1 d}}"), "2024-03-01T12:34:56.007Z");
            assert_eq!(r("{{$localDatetime 'HH:mm'}}"), "13:34");
            let n: i64 = r("{{$randomInt 5 10}}").parse().unwrap();
            assert!((5..10).contains(&n));
            assert_eq!(r("{{$processEnv KEY}}{{$env.KEY}}"), "sesamesesame");
            assert_eq!(r("{{$dotenv B}}|{{$dotenv C}}"), "two # 2|3");
            for bad in [
                "{{$what}}",
                "{{$randomInt 5}}",
                "{{$randomInt 5 5}}",
                "{{$timestamp 1}}",
                "{{$dotenv Z}}",
                "{{$datetime}}",
                "{{$}}",
            ] {
                assert!(s.resolve(bad).is_err(), "{bad}");
            }
        });
    }

    #[test]
    fn earlier_responses() {
        with(&[], false, |s| {
            let r = |t: &str| s.resolve(t).unwrap();
            assert_eq!(r("{{login.response.body.$.token}}"), "t1");
            assert_eq!(r("{{login.response.body.token}}"), "t1");
            assert_eq!(r("{{login.response.body.$.items[-1].id}}"), "22");
            assert_eq!(r("{{login.response.body.$['a b']}}"), "true");
            assert_eq!(r("{{login.response.body.$.items[0]}}"), "{\"id\":1}");
            assert_eq!(r("{{login.response.headers.x-id}}"), "7");
            assert_eq!(r("{{login.request.body.$.user}}"), "me");
            assert!(r("{{login.response.body.*}}").starts_with("{\"token"));
            assert!(s
                .resolve("{{other.response.body.x}}")
                .unwrap_err()
                .contains("first"));
            assert!(s
                .resolve("{{none.response.body.x}}")
                .unwrap_err()
                .contains("no request"));
            assert!(s.resolve("{{login.response.body.$.zzz}}").is_err());
            assert!(s.resolve("{{login.response.status}}").is_err());
        });
    }

    #[test]
    fn basic_authorization() {
        assert_eq!(authorization("Basic me:pw"), "Basic bWU6cHc=");
        assert_eq!(authorization("basic me pw"), "Basic bWU6cHc=");
        assert_eq!(authorization("Basic bWU6cHc="), "Basic bWU6cHc=");
        assert_eq!(authorization("Bearer a:b"), "Bearer a:b");
    }
}
