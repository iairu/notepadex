//! gRPC messages: described by `.proto` files or by the server itself
//! (server reflection), written as JSON.

use prost::Message as _;
use prost_reflect::{DescriptorPool, DynamicMessage, MethodDescriptor, SerializeOptions};
use std::collections::HashMap;

/// The two versions of server reflection; the older one is still common.
pub const REFLECTION: [&str; 2] = [
    "grpc.reflection.v1.ServerReflection",
    "grpc.reflection.v1alpha.ServerReflection",
];

/// The most a message may have.
const MAX_MESSAGE: usize = 50 * 1024 * 1024;

// ---- .proto files -------------------------------------------------------

struct Sources(HashMap<String, String>);

impl protox::file::FileResolver for Sources {
    fn open_file(&self, name: &str) -> Result<protox::file::File, protox::Error> {
        match self.0.get(name) {
            Some(text) => protox::file::File::from_source(name, text),
            None => Err(protox::Error::file_not_found(name)),
        }
    }
}

fn folder(path: &str) -> &str {
    path.rfind(['/', '\\']).map_or("", |i| &path[..=i])
}

/// Compiles `.proto` files to a `FileDescriptorSet`. Their imports are
/// looked for in `imports`, beside each of them, and beside the document.
pub fn compile(
    protos: &[String],
    imports: &[String],
    read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    use protox::file::{ChainFileResolver, File, GoogleFileResolver};
    let mut folders: Vec<String> = Vec::new();
    for i in imports {
        let slash = if i.ends_with(['/', '\\']) { "" } else { "/" };
        folders.push(format!("{i}{slash}"));
    }
    folders.extend(protos.iter().map(|p| folder(p).to_string()));
    folders.push(String::new());
    let text = |path: &str| -> Result<String, String> {
        String::from_utf8(read(path)?).map_err(|_| format!("{path} is not UTF-8."))
    };
    let mut sources = HashMap::new();
    let mut roots = Vec::new();
    let mut open = Vec::new();
    for p in protos {
        // the name another file would import it by
        let name = folders
            .iter()
            .find_map(|f| p.strip_prefix(f.as_str()).filter(|_| !f.is_empty()))
            .unwrap_or(p)
            .to_string();
        open.push((name.clone(), text(p)?));
        roots.push(name);
    }
    while let Some((name, source)) = open.pop() {
        if sources.contains_key(&name) {
            continue;
        }
        let file = File::from_source(&name, &source).map_err(|e| describe(&e))?;
        for import in &file.file_descriptor_proto().dependency {
            if sources.contains_key(import) {
                continue;
            }
            // what is not found is a file of Google's, or an error that
            // the compiler words better
            let found = folders
                .iter()
                .find_map(|f| text(&format!("{f}{import}")).ok());
            if let Some(t) = found {
                open.push((import.clone(), t));
            }
        }
        sources.insert(name, source);
    }
    let mut resolver = ChainFileResolver::new();
    resolver.add(Sources(sources));
    resolver.add(GoogleFileResolver::new());
    let mut compiler = protox::Compiler::with_file_resolver(resolver);
    compiler.include_imports(true);
    compiler.open_files(&roots).map_err(|e| describe(&e))?;
    Ok(compiler.encode_file_descriptor_set())
}

fn describe(e: &protox::Error) -> String {
    match e.file() {
        Some(f) => format!("{f}: {e}"),
        None => e.to_string(),
    }
}

// ---- the method ------------------------------------------------------------

/// A method that can be called.
#[derive(Clone)]
pub struct Method(MethodDescriptor);

impl Method {
    /// Finds a method in a `FileDescriptorSet`.
    pub fn find(descriptors: &[u8], service: &str, method: &str) -> Result<Method, String> {
        let pool = DescriptorPool::decode(descriptors).map_err(|e| e.to_string())?;
        let Some(s) = pool.get_service_by_name(service) else {
            let known: Vec<String> = pool.services().map(|s| s.full_name().to_string()).collect();
            return Err(format!(
                "There is no service {service}. Known: {}.",
                list(&known)
            ));
        };
        let found = s.methods().find(|m| m.name() == method);
        found.map(Method).ok_or_else(|| {
            let known: Vec<String> = s.methods().map(|m| m.name().to_string()).collect();
            format!(
                "{service} has no method {method}. It has: {}.",
                list(&known)
            )
        })
    }

    /// Whether the client may send several messages.
    pub fn takes_many(&self) -> bool {
        self.0.is_client_streaming()
    }

    /// Whether the server may answer with several.
    pub fn answers_many(&self) -> bool {
        self.0.is_server_streaming()
    }

    /// A message from JSON, framed as it is sent.
    pub fn encode(&self, json: &[u8]) -> Result<Vec<u8>, String> {
        let input = self.0.input();
        let name = input.full_name().to_string();
        let mut de = serde_json::Deserializer::from_slice(json);
        let m = DynamicMessage::deserialize(input, &mut de)
            .and_then(|m| de.end().map(|()| m))
            .map_err(|e| format!("The message is not a {name}: {e}"))?;
        Ok(frame(&m.encode_to_vec()))
    }

    /// A message that came, as JSON.
    pub fn decode(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let output = self.0.output();
        let name = output.full_name().to_string();
        let m = DynamicMessage::decode(output, bytes)
            .map_err(|e| format!("The answer is not a {name}: {e}"))?;
        let mut out = Vec::new();
        let options = SerializeOptions::new().skip_default_fields(false);
        m.serialize_with_options(&mut serde_json::Serializer::new(&mut out), &options)
            .map_err(|e| e.to_string())?;
        Ok(out)
    }
}

fn list(names: &[String]) -> String {
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}

// ---- frames ---------------------------------------------------------------

/// A message with its length before it.
pub fn frame(message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(message.len() + 5);
    out.push(0);
    out.extend((message.len() as u32).to_be_bytes());
    out.extend(message);
    out
}

/// Takes the first whole message out of what arrived.
pub fn unframe(buffer: &mut Vec<u8>) -> Result<Option<Vec<u8>>, String> {
    let Some(head) = buffer.first_chunk::<5>() else {
        return Ok(None);
    };
    if head[0] != 0 {
        return Err("The server compressed a message, which was not asked for.".into());
    }
    let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if len > MAX_MESSAGE {
        return Err("The server sent a message of more than 50 MB.".into());
    }
    if buffer.len() < len + 5 {
        return Ok(None);
    }
    let message = buffer[5..len + 5].to_vec();
    buffer.drain(..len + 5);
    Ok(Some(message))
}

/// `grpc-message`, which is percent-encoded.
pub fn status_message(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |i: usize| b.get(i).and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---- server reflection --------------------------------------------------------

/// `ServerReflectionRequest` and its response, the same in both versions.
#[derive(Clone, PartialEq, prost::Message)]
struct Ask {
    #[prost(string, optional, tag = "3")]
    file_by_filename: Option<String>,
    #[prost(string, optional, tag = "4")]
    file_containing_symbol: Option<String>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Answer {
    #[prost(message, optional, tag = "4")]
    files: Option<Files>,
    #[prost(message, optional, tag = "7")]
    error: Option<Refusal>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Files {
    #[prost(bytes = "vec", repeated, tag = "1")]
    file: Vec<Vec<u8>>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Refusal {
    #[prost(int32, tag = "1")]
    code: i32,
    #[prost(string, tag = "2")]
    message: String,
}

/// What is needed of a `FileDescriptorProto`.
#[derive(Clone, PartialEq, prost::Message)]
struct Head {
    #[prost(string, optional, tag = "1")]
    name: Option<String>,
    #[prost(string, repeated, tag = "3")]
    dependency: Vec<String>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Set {
    #[prost(bytes = "vec", repeated, tag = "1")]
    file: Vec<Vec<u8>>,
}

/// Collects the descriptors of a service from a server, question by
/// question.
pub struct Reflection {
    service: String,
    files: Vec<(Head, Vec<u8>)>,
    asked: Vec<String>,
}

impl Reflection {
    pub fn new(service: &str) -> Reflection {
        Reflection {
            service: service.to_string(),
            files: Vec::new(),
            asked: Vec::new(),
        }
    }

    fn missing(&self) -> Option<&String> {
        self.files
            .iter()
            .flat_map(|(h, _)| &h.dependency)
            .find(|d| !self.files.iter().any(|(h, _)| h.name.as_ref() == Some(d)))
    }

    /// The next question, framed; `None` when all is known.
    pub fn question(&mut self) -> Result<Option<Vec<u8>>, String> {
        let ask = if self.files.is_empty() {
            Ask {
                file_containing_symbol: Some(self.service.clone()),
                ..Default::default()
            }
        } else {
            let Some(name) = self.missing().cloned() else {
                return Ok(None);
            };
            if self.asked.contains(&name) {
                return Err(format!("The server does not describe {name}."));
            }
            self.asked.push(name.clone());
            Ask {
                file_by_filename: Some(name),
                ..Default::default()
            }
        };
        Ok(Some(frame(&ask.encode_to_vec())))
    }

    pub fn answer(&mut self, message: &[u8]) -> Result<(), String> {
        let a = Answer::decode(message).map_err(|e| e.to_string())?;
        let known = self.files.len();
        for bytes in a.files.unwrap_or_default().file {
            let head = Head::decode(bytes.as_slice()).map_err(|e| e.to_string())?;
            if !self.files.iter().any(|(h, _)| h.name == head.name) {
                self.files.push((head, bytes));
            }
        }
        if self.files.len() > known {
            return Ok(());
        }
        // Google's own files are known here
        if let Some(name) = self.asked.last() {
            if let Some(f) = DescriptorPool::global().get_file_by_name(name) {
                let bytes = f.encode_to_vec();
                let head = Head::decode(bytes.as_slice()).map_err(|e| e.to_string())?;
                self.files.push((head, bytes));
                return Ok(());
            }
        }
        Err(match a.error {
            Some(e) if self.files.is_empty() => format!(
                "The server does not know the service {}: {}",
                self.service, e.message
            ),
            Some(e) => format!("The server does not describe its messages: {}", e.message),
            None => format!("The server does not describe {}.", self.service),
        })
    }

    /// Everything as a `FileDescriptorSet`, each file after those it needs.
    pub fn finish(self) -> Vec<u8> {
        let mut left = self.files;
        let mut set = Set::default();
        let mut done: Vec<Option<String>> = Vec::new();
        while !left.is_empty() {
            let ready = left
                .iter()
                .position(|(h, _)| {
                    h.dependency
                        .iter()
                        .all(|d| done.iter().any(|n| n.as_ref() == Some(d)))
                })
                // a circle: the pool says what is wrong with it
                .unwrap_or(0);
            let (head, bytes) = left.remove(ready);
            done.push(head.name);
            set.file.push(bytes);
        }
        set.encode_to_vec()
    }
}
