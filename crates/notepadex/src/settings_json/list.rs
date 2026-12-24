//! Preferences > All settings: a new tab with every setting there is, what
//! it does and its value now, as a `settings.json` one can copy from.

use serde_json::Value;

use super::{prefs, stores, KEYS};
use crate::app::App;

const HEAD: &str = "\
// Every setting settings.json can have, with its value now. To set one, copy
// it into your settings.json (Settings > Preferences > Edit settings.json...)
// with the section it is in. Only what is there counts: a setting you leave
// out is as Preferences, the View menu or its window has it.
";

/// The setting `name` with its description, inside its section.
fn line(out: &mut String, name: &str, what: &str, takes: &str, now: &Value, usual: Option<&Value>) {
    let mut about = format!("{what} ({takes}");
    if let Some(d) = usual.filter(|d| *d != now) {
        about += &format!("; default: {d}");
    }
    for l in (about + ")").lines() {
        *out += &format!("    // {l}\n");
    }
    let value = serde_json::to_string_pretty(now).unwrap_or_default();
    // short lists on one line
    let short = now.to_string();
    let value = if short.len() < 72 { short } else { value };
    *out += &format!(
        "    {}: {},\n",
        Value::from(name),
        value.replace('\n', "\n    ")
    );
}

pub fn text(app: &App) -> String {
    let mut out = String::from(HEAD);
    out += "{\n  // Also for one language, in \"languages\", or one project, in its\n  // .zed/settings.json:\n";
    for (key, what, _) in KEYS {
        out += &format!("  // \"{key}\": {what}\n");
    }
    let now = crate::config::snapshot(app);
    let mut sections: Vec<&str> = Vec::new();
    for p in prefs::all() {
        if !sections.contains(&p.section) {
            sections.push(p.section);
        }
    }
    for section in sections {
        out += &format!("\n  {}: {{\n", Value::from(section));
        for p in prefs::all().iter().filter(|p| p.section == section) {
            let value = |v: Option<&String>| prefs::shown(p, v.map(String::as_str));
            let usual = value(app.config.default_of(&p.key));
            // half typed into its field: as it was
            let Some(now) = value(now.get(&p.key)).or(usual.clone()) else {
                continue;
            };
            line(
                &mut out,
                p.name,
                &p.what,
                &p.held.takes(),
                &now,
                usual.as_ref(),
            );
        }
        out += "  },\n";
    }
    for store in stores::STORES {
        out += &format!("\n  // {}\n", store.window);
        out += &format!("  {}: {{\n", Value::from(store.section));
        let values = stores::values(store);
        for ((name, _, kind, what), (_, now)) in store.keys.iter().zip(values) {
            match now {
                Some(now) => line(&mut out, name, what, &kind.takes(), &now, None),
                // never changed, and no file says what it is
                None => out += &format!("    // \"{name}\": {what} ({})\n", kind.takes()),
            }
        }
        out += "  },\n";
    }
    out + "}\n"
}

/// Opens the list in a new tab.
pub fn open(app: &mut App, ctx: &egui::Context) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "settings.json is not read in the web app");
        return;
    }
    let text = text(app);
    crate::http_client::new_document(app, &text, "json5");
}
