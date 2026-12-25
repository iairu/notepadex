//! What the debugger takes from an extension besides its adapter: the
//! adapter's JSON schema (`debug_adapter_schemas/<adapter>.json`), which
//! lists and checks the settings of a launch configuration, and its debug
//! locators, which turn a build task into what to launch (zedex's
//! `DapLocator`s).

use serde_json::{Map, Value};

/// A setting of an adapter's configuration, from its schema.
#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub name: String,
    pub description: String,
    /// The JSON types it takes ("string", "boolean"...), empty for any.
    pub types: Vec<String>,
    /// What "Add setting" puts in.
    pub default: Value,
}

/// The adapter schemas zedex extensions ship are an object schema whose
/// settings may sit in `allOf` / `anyOf` / `oneOf` branches and in their
/// `if` / `then` / `else`: the branches of a schema, itself first.
fn branches(schema: &Value) -> Vec<&Value> {
    let mut out = vec![schema];
    let mut i = 0;
    while i < out.len() {
        let s = out[i];
        for k in ["allOf", "anyOf", "oneOf"] {
            if let Some(list) = s.get(k).and_then(Value::as_array) {
                out.extend(list.iter());
            }
        }
        for k in ["then", "else"] {
            if let Some(b) = s.get(k).filter(|b| b.is_object()) {
                out.push(b);
            }
        }
        i += 1;
        if out.len() > 500 {
            break;
        }
    }
    out
}

fn types_of(p: &Value) -> Vec<String> {
    match p.get("type") {
        Some(Value::String(t)) => vec![t.clone()],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|t| t.as_str().map(str::to_string))
            .collect(),
        _ => match p.get("enum").and_then(Value::as_array) {
            Some(e) if e.iter().all(Value::is_string) => vec!["string".into()],
            _ => Vec::new(),
        },
    }
}

/// The settings a schema lists, in its order, each once.
pub fn settings(schema: &Value) -> Vec<Setting> {
    let mut out: Vec<Setting> = Vec::new();
    for b in branches(schema) {
        let Some(props) = b.get("properties").and_then(Value::as_object) else {
            continue;
        };
        for (name, p) in props {
            let description = p
                .get("description")
                .or_else(|| p.get("markdownDescription"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if let Some(have) = out.iter_mut().find(|s| s.name == *name) {
                if have.description.is_empty() {
                    have.description = description;
                }
                continue;
            }
            let types = types_of(p);
            let default = p
                .get("default")
                .cloned()
                .or_else(|| p.get("const").cloned())
                .or_else(|| p.get("enum")?.as_array()?.first().cloned())
                .unwrap_or_else(|| match types.first().map(String::as_str) {
                    Some("boolean") => Value::Bool(false),
                    Some("number") | Some("integer") => Value::from(0),
                    Some("array") => Value::Array(Vec::new()),
                    Some("object") => Value::Object(Map::new()),
                    _ => Value::String(String::new()),
                });
            out.push(Setting {
                name: name.clone(),
                description,
                types,
                default,
            });
        }
    }
    out
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn type_fits(v: &Value, types: &[String]) -> bool {
    let t = type_name(v);
    types.is_empty()
        || types
            .iter()
            .any(|w| w == t || (w == "number" && t == "integer"))
}

/// Whether `config` meets an `if` schema: the `const` and `enum` of its
/// properties (as the adapter schemas use it, on "request").
fn meets(config: &Map<String, Value>, cond: &Value) -> bool {
    let Some(props) = cond.get("properties").and_then(Value::as_object) else {
        return true;
    };
    props.iter().all(|(name, p)| match config.get(name) {
        None => !cond
            .get("required")
            .and_then(Value::as_array)
            .is_some_and(|r| r.iter().any(|n| n == name)),
        Some(v) => {
            p.get("const").is_none_or(|c| c == v)
                && p.get("enum")
                    .and_then(Value::as_array)
                    .is_none_or(|e| e.contains(v))
        }
    })
}

/// What is wrong with `config` by the schema: settings it needs and does
/// not have, and settings of the wrong type or outside their choices.
/// Settings the schema does not know are left alone (adapters take more
/// than their schemas say).
pub fn check(schema: &Value, config: &Value) -> Vec<String> {
    let Some(config) = config.as_object() else {
        return vec!["The configuration is not a JSON object.".into()];
    };
    let mut problems = Vec::new();
    // the branches that apply: `if` met gives `then`, else `else`
    let mut apply = vec![schema];
    let mut i = 0;
    while i < apply.len() && apply.len() < 500 {
        let s = apply[i];
        if let Some(list) = s.get("allOf").and_then(Value::as_array) {
            apply.extend(list.iter());
        }
        if let Some(cond) = s.get("if") {
            let next = if meets(config, cond) { "then" } else { "else" };
            if let Some(b) = s.get(next).filter(|b| b.is_object()) {
                apply.push(b);
            }
        }
        i += 1;
    }
    for s in &apply {
        for name in s
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let p = format!("\"{name}\" is required.");
            if !config.contains_key(name) && !problems.contains(&p) {
                problems.push(p);
            }
        }
        let Some(props) = s.get("properties").and_then(Value::as_object) else {
            continue;
        };
        for (name, p) in props {
            let Some(v) = config.get(name) else {
                continue;
            };
            let types = types_of(p);
            let problem = if !type_fits(v, &types) {
                Some(format!("\"{name}\" takes {}.", types.join(" or ")))
            } else if let Some(e) = p.get("enum").and_then(Value::as_array) {
                (!e.contains(v)).then(|| {
                    let choices: Vec<String> = e.iter().map(Value::to_string).collect();
                    format!("\"{name}\" is one of {}.", choices.join(", "))
                })
            } else {
                None
            };
            if let Some(p) = problem {
                if !problems.contains(&p) {
                    problems.push(p);
                }
            }
        }
    }
    problems
}

/// `config` (a JSON object) with setting `name` added.
pub fn add_setting(config: &Value, name: &str, value: Value) -> Value {
    let mut map = config.as_object().cloned().unwrap_or_default();
    map.entry(name.to_string()).or_insert(value);
    Value::Object(map)
}

/// The settings of `extra` over `config`, as zedex's
/// `merge_non_null_json_value_into`: objects merge, a null leaves the
/// setting as it was.
pub fn merge(extra: Value, config: &mut Value) {
    match (extra, config) {
        (Value::Null, _) => {}
        (Value::Object(extra), Value::Object(config)) => {
            for (k, v) in extra {
                match config.get_mut(&k) {
                    Some(c) => merge(v, c),
                    None => {
                        if !v.is_null() {
                            config.insert(k, v);
                        }
                    }
                }
            }
        }
        (extra, config) => *config = extra,
    }
}

/// What a locator found to launch, as settings: for an adapter that has
/// no configuration of its own for a generic launch.
pub fn request_settings(request: &nex_ext_host::DebugRequest) -> Value {
    match request {
        nex_ext_host::DebugRequest::Launch(l) => {
            let mut m = Map::new();
            m.insert("request".into(), "launch".into());
            m.insert("program".into(), l.program.clone().into());
            if !l.args.is_empty() {
                m.insert("args".into(), l.args.clone().into());
            }
            if let Some(c) = &l.cwd {
                m.insert("cwd".into(), c.clone().into());
            }
            if !l.envs.is_empty() {
                let env: Map<String, Value> = l
                    .envs
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone().into()))
                    .collect();
                m.insert("env".into(), Value::Object(env));
            }
            Value::Object(m)
        }
        nex_ext_host::DebugRequest::Attach(a) => {
            let mut m = Map::new();
            m.insert("request".into(), "attach".into());
            if let Some(p) = a.process_id {
                m.insert("processId".into(), p.into());
            }
            Value::Object(m)
        }
    }
}

/// The build step of a scenario: a task to run before debugging, whose
/// result a debug locator may turn into what to launch.
#[derive(Debug, Clone, PartialEq)]
pub enum Build {
    /// A task of the project (`tasks.json`), by its label.
    Task(String),
    /// A task of the scenario's own, and the locator that knows it (when
    /// a locator made the scenario).
    Template {
        task: Box<crate::tasks::TaskDef>,
        locator: Option<String>,
    },
}

/// The `build` of a `debug.json` scenario: a task label, or a task.
pub fn parse_build(v: &Value) -> Option<Build> {
    match v {
        Value::String(s) => Some(Build::Task(s.clone())),
        Value::Object(o) => {
            let mut o = o.clone();
            let locator = o
                .remove("locator")
                .and_then(|l| l.as_str().map(str::to_string));
            o.entry("label").or_insert_with(|| "Build".into());
            let text = Value::Array(vec![Value::Object(o)]).to_string();
            let task = crate::tasks::parse_tasks_json(&text, "debug.json")
                .ok()?
                .into_iter()
                .next()?;
            let task = Box::new(task);
            Some(Build::Template { task, locator })
        }
        _ => None,
    }
}

/// The paths of the editor in a build task, as `server` has them.
pub fn task_on(server: &nex_core::ssh::Server, t: &mut crate::tasks::Resolved) {
    let on = |s: &mut String| *s = nex_core::there::text_on(server, s);
    on(&mut t.command);
    t.args.iter_mut().for_each(on);
    t.env.iter_mut().for_each(|(_, v)| on(v));
    if let Some(c) = &mut t.cwd {
        *c = nex_core::there::text_on(server, &c.to_string_lossy()).into();
    }
}

/// A build task as the extension API has it.
pub fn template(t: &crate::tasks::Resolved) -> nex_ext_host::TaskTemplate {
    nex_ext_host::TaskTemplate {
        label: t.label.clone(),
        command: t.command.clone(),
        args: t.args.clone(),
        env: t.env.clone(),
        cwd: t.cwd.as_ref().map(|c| c.display().to_string()),
    }
}

/// A task an extension's locator made, as NotepadEX writes tasks.
pub fn task_def(t: &nex_ext_host::TaskTemplate) -> crate::tasks::TaskDef {
    crate::tasks::TaskDef {
        label: t.label.clone(),
        command: t.command.clone(),
        args: t.args.clone(),
        env: t.env.iter().cloned().collect(),
        cwd: t.cwd.clone(),
        source: "debug locator".into(),
        ..Default::default()
    }
}

/// Runs a build task to its end, with the variables `activated` of the
/// project's toolchains where it has none of its own. `Err` with the end of its output when it
/// fails. `there`: the server it runs on, and the project's folder there.
/// `limits`: what it may open (crate::restricted).
pub fn run_build(
    task: &crate::tasks::Resolved,
    activated: &[(String, String)],
    there: Option<&(nex_core::ssh::Server, String)>,
    limits: Option<&nex_fence::Limits>,
) -> Result<(), String> {
    if let Some((server, dir)) = there {
        let cwd = task.cwd.as_ref().map(|c| c.to_string_lossy());
        let cwd = cwd.map(|c| nex_core::there::text_on(server, &c));
        let dir = cwd.as_ref().filter(|c| c.starts_with('/')).unwrap_or(dir);
        let script = crate::tasks::remote_script(server, dir, task, &task.env, limits);
        // what it says comes on both streams; the last of it is enough
        let script = format!("{{ {script}\n}} 2>&1");
        return nex_core::ssh::run(server, &crate::remote::sh(&script))
            .map(drop)
            .map_err(|e| {
                format!(
                    "the build task \"{}\" failed on {}: {}",
                    task.label,
                    nex_core::there::label(server),
                    tail(&e)
                )
            });
    }
    let windows = cfg!(windows);
    let argv = crate::tasks::argv(task, windows);
    let (program, args) = argv.split_first().ok_or("the build task is empty")?;
    let mut cmd = match limits {
        Some(l) => l.command(std::path::Path::new(program))?,
        None => std::process::Command::new(program),
    };
    cmd.args(args)
        .envs(activated.iter().chain(&task.env).map(|(k, v)| (k, v)))
        .stdin(std::process::Stdio::null());
    if let Some(c) = &task.cwd {
        cmd.current_dir(c);
    }
    nex_lsp::install::hide_console(&mut cmd);
    let out = cmd
        .output()
        .map_err(|e| format!("the build task \"{}\" did not start: {e}", task.label))?;
    if out.status.success() {
        return Ok(());
    }
    let text =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    Err(format!(
        "the build task \"{}\" failed ({}): {}",
        task.label,
        out.status,
        tail(&text)
    ))
}

/// The last lines of what a build said.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(6)..].join("\n")
}

/// The variables of a task as a program on `server` has them: the paths
/// among them are of the editor.
pub fn vars_on(server: &nex_core::ssh::Server, vars: &mut crate::tasks::Context) {
    for (k, v) in vars.iter_mut() {
        match k.as_str() {
            "ZED_SELECTED_TEXT" | "ZED_SYMBOL" => {}
            "ZED_RELATIVE_FILE" | "ZED_RELATIVE_DIR" => {
                *v = v.replace('\\', "/");
                if server.kind != nex_core::ssh::Kind::Wsl {
                    // the names of stand-ins are encoded
                    let names: Vec<String> =
                        v.split('/').map(nex_core::ssh::percent_decode).collect();
                    *v = names.join("/");
                }
            }
            _ => *v = nex_core::there::text_on(server, v),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "properties": {
                "request": { "type": "string", "enum": ["launch", "attach"], "description": "Launch or attach" },
                "stopOnEntry": { "type": "boolean" }
            },
            "required": ["request"],
            "allOf": [
                {
                    "if": { "properties": { "request": { "const": "launch" } }, "required": ["request"] },
                    "then": {
                        "properties": {
                            "program": { "type": "string", "description": "The program" },
                            "args": { "type": "array", "default": ["--x"] }
                        },
                        "required": ["program"]
                    },
                    "else": {
                        "properties": { "processId": { "type": ["integer", "string"] } }
                    }
                }
            ]
        })
    }

    #[test]
    fn settings_come_from_every_branch() {
        let s = settings(&schema());
        let names: Vec<&str> = s.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["request", "stopOnEntry", "program", "args", "processId"]
        );
        assert_eq!(s[0].default, json!("launch"));
        assert_eq!(s[0].description, "Launch or attach");
        assert_eq!(s[1].default, json!(false));
        assert_eq!(s[3].default, json!(["--x"]));
        assert_eq!(s[4].types, ["integer", "string"]);
    }

    #[test]
    fn configurations_are_checked_by_their_branch() {
        let sc = schema();
        assert_eq!(check(&sc, &json!({})), ["\"request\" is required."]);
        assert_eq!(
            check(&sc, &json!({"request": "launch"})),
            ["\"program\" is required."]
        );
        assert!(check(&sc, &json!({"request": "attach", "processId": 4})).is_empty());
        assert!(check(&sc, &json!({"request": "launch", "program": "a", "x": 1})).is_empty());
        assert_eq!(
            check(&sc, &json!({"request": "run"})),
            ["\"request\" is one of \"launch\", \"attach\"."]
        );
        assert_eq!(
            check(&sc, &json!({"request": "attach", "stopOnEntry": "yes"})),
            ["\"stopOnEntry\" takes boolean."]
        );
        assert_eq!(check(&sc, &json!([1])).len(), 1);
    }

    #[test]
    fn settings_are_added_and_merged() {
        let c = add_setting(&json!({"a": 1}), "b", json!(true));
        assert_eq!(c, json!({"a": 1, "b": true}));
        assert_eq!(add_setting(&c, "a", json!(2))["a"], 1);
        let mut config = json!({"program": "x", "env": {"A": "1"}, "args": ["a"]});
        merge(
            json!({"env": {"B": "2"}, "args": ["b"], "cwd": null, "stop": true}),
            &mut config,
        );
        assert_eq!(
            config,
            json!({"program": "x", "env": {"A": "1", "B": "2"}, "args": ["b"], "stop": true})
        );
    }

    #[test]
    fn builds_are_a_task_label_or_a_task() {
        assert_eq!(
            parse_build(&json!("make")),
            Some(Build::Task("make".into()))
        );
        let Some(Build::Template { task, locator }) = parse_build(&json!({
            "command": "cargo",
            "args": ["build"],
            "locator": "cargo"
        })) else {
            panic!("not a template");
        };
        assert_eq!(task.label, "Build");
        assert_eq!(task.command, "cargo");
        assert_eq!(task.args, ["build"]);
        assert_eq!(locator.as_deref(), Some("cargo"));
        assert_eq!(parse_build(&json!(3)), None);
    }

    #[test]
    fn variables_of_a_server() {
        let server = nex_core::ssh::Server::parse("me@host").unwrap();
        let at = |p: &str| {
            let p = nex_core::ssh::local_of(&server, p);
            p.to_string_lossy().into_owned()
        };
        let mut vars: crate::tasks::Context = [
            ("ZED_FILE".to_string(), at("/srv/app/a:b/x.py")),
            ("ZED_RELATIVE_FILE".into(), "a%3Ab/x.py".into()),
            ("ZED_SELECTED_TEXT".into(), at("/srv")),
            ("ZED_ROW".into(), "3".into()),
        ]
        .into_iter()
        .collect();
        vars_on(&server, &mut vars);
        assert_eq!(vars["ZED_FILE"], "/srv/app/a:b/x.py");
        assert_eq!(vars["ZED_RELATIVE_FILE"], "a:b/x.py");
        assert_eq!(vars["ZED_SELECTED_TEXT"], at("/srv"));
        assert_eq!(vars["ZED_ROW"], "3");
    }

    #[test]
    fn a_located_launch_becomes_settings() {
        let r = nex_ext_host::DebugRequest::Launch(nex_ext_host::LaunchRequest {
            program: "target/debug/app".into(),
            cwd: Some("/p".into()),
            args: vec!["-v".into()],
            envs: vec![("RUST_LOG".into(), "debug".into())],
        });
        assert_eq!(
            request_settings(&r),
            json!({"request": "launch", "program": "target/debug/app", "args": ["-v"], "cwd": "/p", "env": {"RUST_LOG": "debug"}})
        );
        let a = nex_ext_host::DebugRequest::Attach(nex_ext_host::AttachRequest {
            process_id: Some(42),
        });
        assert_eq!(
            request_settings(&a),
            json!({"request": "attach", "processId": 42})
        );
    }
}
