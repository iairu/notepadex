//! The models of an external agent: what it says of them when it opens a
//! session, and the one the user picked. Agents list them as a session
//! config option of the category `model`; older ones in a `models` field,
//! set with `session/set_model`.

use super::Thread;
use serde_json::{json, Value};

/// One model an agent offers.
#[derive(Debug, Clone, PartialEq)]
pub struct Offered {
    pub id: String,
    pub name: String,
    pub detail: String,
    /// The heading it is under, when the agent has any.
    pub group: String,
}

/// The models of a session.
#[derive(Debug, Clone, PartialEq)]
pub struct Models {
    /// The config option that sets the model; `None` for an agent that
    /// has `session/set_model`.
    option: Option<String>,
    pub current: String,
    pub list: Vec<Offered>,
}

fn offered(v: &Value, id: &str, group: &str) -> Option<Offered> {
    let id = v[id].as_str()?.to_string();
    let name = v["name"].as_str().filter(|n| !n.trim().is_empty());
    Some(Offered {
        name: name.unwrap_or(&id).to_string(),
        detail: v["description"].as_str().unwrap_or_default().to_string(),
        group: group.to_string(),
        id,
    })
}

impl Models {
    /// Reads them from the answer that opened a session, or from a
    /// `config_option_update`.
    pub fn read(v: &Value) -> Option<Models> {
        let options = v["configOptions"].as_array().into_iter().flatten();
        let mut selects = options.filter(|o| o["options"].is_array());
        let option = selects
            .clone()
            .find(|o| o["category"] == "model")
            .or_else(|| selects.find(|o| o["category"].is_null() && o["id"] == "model"));
        let models = match option {
            Some(o) => {
                let mut list = Vec::new();
                for x in o["options"].as_array().into_iter().flatten() {
                    match x["options"].as_array() {
                        Some(group) => {
                            let title = x["name"].as_str().unwrap_or_default();
                            list.extend(group.iter().filter_map(|m| offered(m, "value", title)));
                        }
                        None => list.extend(offered(x, "value", "")),
                    }
                }
                Models {
                    option: Some(o["id"].as_str()?.to_string()),
                    current: o["currentValue"].as_str().unwrap_or_default().to_string(),
                    list,
                }
            }
            None => {
                let m = &v["models"];
                let list = m["availableModels"].as_array()?;
                Models {
                    option: None,
                    current: m["currentModelId"].as_str().unwrap_or_default().to_string(),
                    list: list
                        .iter()
                        .filter_map(|m| offered(m, "modelId", ""))
                        .collect(),
                }
            }
        };
        (!models.list.is_empty()).then_some(models)
    }

    pub fn has(&self, id: &str) -> bool {
        self.list.iter().any(|m| m.id == id)
    }

    /// A model's name for showing.
    pub fn name(&self, id: &str) -> String {
        let found = self.list.iter().find(|m| m.id == id);
        found.map_or_else(|| id.to_string(), |m| m.name.clone())
    }

    /// The request that makes a session use a model.
    pub fn request(&self, session: &str, id: &str) -> (&'static str, Value) {
        match &self.option {
            Some(option) => (
                "session/set_config_option",
                json!({ "sessionId": session, "configId": option, "value": id }),
            ),
            None => (
                "session/set_model",
                json!({ "sessionId": session, "modelId": id }),
            ),
        }
    }

    /// The agent answered [`Models::request`] for `id`: it says all its
    /// options again, or nothing.
    pub fn answered(&mut self, v: &Value, id: &str) {
        match Models::read(v) {
            Some(new) => *self = new,
            None => self.current = id.to_string(),
        }
    }
}

impl Thread {
    /// The agent says its session's models anew: when it left the one the
    /// thread uses by itself, the thread goes along.
    pub(super) fn models_changed(&mut self, new: Models) {
        let old = self.models.as_ref().map(|m| &m.current);
        if old.is_some() && self.agent_model.as_ref() == old && !self.setting_model {
            self.agent_model = Some(new.current.clone());
        }
        self.models = Some(new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_read() {
        let m = Models::read(&json!({ "sessionId": "s", "configOptions": [
            { "id": "mode", "category": "mode", "type": "select", "currentValue": "ask",
              "options": [{ "value": "ask", "name": "Ask" }] },
            { "id": "llm", "category": "model", "type": "select", "currentValue": "b", "options": [
                { "group": "x", "name": "Big", "options": [{ "value": "a", "name": "A", "description": "Slow" }] },
                { "group": "y", "name": "Small", "options": [{ "value": "b", "name": "" }] },
            ] },
        ] }))
        .unwrap();
        assert_eq!(m.current, "b");
        assert_eq!((m.name("a"), m.name("b")), ("A".into(), "b".into()));
        assert_eq!(
            (m.list[0].group.as_str(), m.list[0].detail.as_str()),
            ("Big", "Slow")
        );
        assert!(m.has("a") && !m.has("ask"));
        assert_eq!(
            m.request("s", "a"),
            (
                "session/set_config_option",
                json!({ "sessionId": "s", "configId": "llm", "value": "a" })
            )
        );
    }

    #[test]
    fn older_agents_are_read() {
        let mut m = Models::read(&json!({ "models": {
            "currentModelId": "a",
            "availableModels": [{ "modelId": "a", "name": "A" }, { "modelId": "b", "name": "B" }],
        } }))
        .unwrap();
        assert_eq!(
            m.request("s", "b"),
            (
                "session/set_model",
                json!({ "sessionId": "s", "modelId": "b" })
            )
        );
        m.answered(&Value::Null, "b");
        assert_eq!(m.current, "b");
        for none in [
            json!({}),
            json!({ "models": null }),
            json!({ "configOptions": [] }),
            json!({ "configOptions": [{ "id": "model", "type": "boolean", "currentValue": true }] }),
        ] {
            assert_eq!(Models::read(&none), None);
        }
    }

    #[test]
    fn a_thread_goes_along_with_its_agent() {
        let models = |current: &str| Models {
            option: None,
            current: current.into(),
            list: Vec::new(),
        };
        let mut t = Thread::default();
        t.models_changed(models("a"));
        // (nothing was picked: nothing is held on to)
        assert_eq!(t.agent_model, None);
        t.agent_model = Some("b".into());
        t.models_changed(models("a"));
        assert_eq!(t.agent_model.as_deref(), Some("b"));
        t.models_changed(models("b"));
        t.models_changed(models("c"));
        assert_eq!(t.agent_model.as_deref(), Some("c"));
    }
}
