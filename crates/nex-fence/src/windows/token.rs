//! Without the account: the program runs as the user, with a token that has
//! a list of restricting identities. That needs no administrator. Windows
//! then opens to it only what is open to the user and also to one of the
//! list, which has the groups of everybody here, but not the user: so the
//! profile is closed.
//!
//! What is open again has an entry in its permissions for an identity that
//! is nobody's ([`identity`]): one for what every program may open, and one
//! for each place that is a program's own. So their number has no limit, and
//! a program has only those that it was started with.
//!
//! What does not work so:
//!
//! * Windows' own TLS (SChannel), which refuses such a token. Git is told to
//!   use the other one it brings; cargo and .NET cannot download anything.
//! * Limits for sites: the Windows Firewall is an administrator's.
//!
//! An AppContainer would close the network too. But in one nobody opens
//! `NUL` or asks what `C:\` is, without which Git, Node.js and PowerShell
//! do not start.

use super::*;

const OUTER: &str = "--nex-fence-token";
const COMMON: &str = "common";

/// The identity that `what` is opened to. Its form is that of an account of
/// a domain that does not exist.
fn identity(what: &str) -> Sid {
    let h = hash(&format!("NotepadEX {what}"));
    Sid::new(5, &[21, h[0], h[1], h[2], h[3] | 1 << 31])
}

/// How `program` ([`crate::key`]) runs with such a token.
pub fn command(key: &str, program: &Path, rules: &Rules, data: &Path) -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot fence the program in: {e}"))?;
    let data = crate::rules::real(data).unwrap_or_else(|| data.to_path_buf());
    let spec = json!({
        "key": key, "data": data.to_string_lossy(), "places": places(rules, &data),
    });
    let mut cmd = Command::new(exe);
    cmd.arg(OUTER).arg(program).env(VARIABLE, spec.to_string());
    Ok(cmd)
}

/// The part of [`super::run_if_asked`] that is about this.
pub fn run(first: &OsStr, args: &[OsString]) -> Option<Result<u32, String>> {
    (first == OUTER).then(|| outer(args))
}

/// What was opened for `what`, kept in a file of `notes`.
fn note(notes: &Path, what: &str) -> Slot {
    let h = hash(what);
    let file = notes.join(format!("{:08x}{:08x}.json", h[0], h[1]));
    let mut slot = Slot::read(file, identity(what));
    slot.key = what.to_string();
    slot
}

fn notes(data: &Path) -> PathBuf {
    data.join("opened-to-tokens")
}

/// Takes the entries out of the permissions again.
pub fn close_all(data: &Path) {
    let data = crate::rules::real(data).unwrap_or_else(|| data.to_path_buf());
    let notes = notes(&data);
    if !notes.is_dir() {
        return;
    }
    let _lock = lock(&notes);
    let home = home();
    let mut above = BTreeSet::new();
    for n in std::fs::read_dir(&notes).into_iter().flatten().flatten() {
        if n.path().extension().is_none_or(|e| e != "json") {
            continue;
        }
        let v = std::fs::read_to_string(n.path()).unwrap_or_default();
        let v: Value = serde_json::from_str(&v).unwrap_or_default();
        let sid = [identity(v["key"].as_str().unwrap_or_default())];
        for (t, _) in v["trees"].as_object().into_iter().flatten() {
            let t = Path::new(t);
            above.extend(home.iter().flat_map(|h| ways(t, h)));
            let _ = close_to(t, &sid, true);
        }
        let _ = std::fs::remove_file(n.path());
    }
    for w in above {
        let _ = close_to(&w, &[identity(COMMON)], false);
    }
}

/// The groups that count for the programs too, besides the identities.
fn groups() -> Result<Vec<Sid>, String> {
    // S-1-5-12: those with restricted tokens, who may read the user's part
    // of the registry
    let mut all = vec![Sid::everyone(), Sid::users(), Sid::new(5, &[12])];
    // this sign-in, whose desktop it is
    let list = token_information(own_token()?.0, TokenLogonSid).ok_or("no sign-in")?;
    // SAFETY: Windows filled the buffer with this structure.
    unsafe {
        let list: *const TOKEN_GROUPS = list.as_ptr().cast();
        if (*list).GroupCount > 0 {
            all.push(Sid::copy((*list).Groups[0].Sid));
        }
    }
    for n in std::env::var("NEX_FENCE_TRY")
        .unwrap_or_default()
        .split(' ')
    {
        let parts: Vec<u32> = n.split('-').filter_map(|p| p.parse().ok()).collect();
        if let Some((a, rest)) = parts.split_first() {
            all.push(Sid::new(*a as u8, rest));
        }
    }
    Ok(all)
}

/// This process's token with the list `only`. What the program makes is
/// open to `own`, one of the list: it could not open its own pipes
/// otherwise.
fn restricted(only: &[Sid], own: &Sid) -> Result<Handle, String> {
    let token = own_token()?;
    let list = |sids: &[Sid]| -> Vec<SID_AND_ATTRIBUTES> {
        let entry = |sid: &Sid| SID_AND_ATTRIBUTES {
            Sid: sid.ptr(),
            Attributes: 0,
        };
        sids.iter().map(entry).collect()
    };
    let administrators = [Sid::new(5, &[32, 544])];
    let (off, only) = (list(&administrators), list(only));
    // SAFETY: every pointer is to something that lives through its call.
    unsafe {
        let mut new = null_mut();
        let ok = CreateRestrictedToken(
            token.0,
            DISABLE_MAX_PRIVILEGE,
            off.len() as u32,
            off.as_ptr(),
            0,
            null(),
            only.len() as u32,
            only.as_ptr(),
            &mut new,
        );
        check(ok, "no limited token")?;
        let new = Handle(new);
        open_default(&new, &[own.clone(), own_sid()?])?;
        Ok(new)
    }
}

/// As the user: opens the places and starts the program.
fn outer(args: &[OsString]) -> Result<u32, String> {
    let (program, args) = args.split_first().ok_or("no program")?;
    let program =
        find(program).ok_or_else(|| format!("{} was not found", Path::new(program).display()))?;
    let spec = std::env::var(VARIABLE).map_err(|e| e.to_string())?;
    let spec: Value = serde_json::from_str(&spec).map_err(|e| e.to_string())?;
    let data = PathBuf::from(spec["data"].as_str().unwrap_or_default());
    let (notes, temp) = (notes(&data), data.join("temp"));
    for d in [&notes, &temp] {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let own = identity(spec["key"].as_str().unwrap_or_default());
    let mut only = groups()?;
    only.extend([own.clone(), identity(COMMON)]);
    {
        let _lock = lock(&notes).ok_or("folders are still being opened for another program")?;
        let mut common = note(&notes, COMMON);
        let way = identity(COMMON);
        let readers = [Sid::users(), Sid::everyone()];
        let home = home();
        let open = |slot: &mut Slot, path: &Path, write: bool| {
            for w in home.iter().flat_map(|h| ways(path, h)) {
                let _ = open_way(&w, &way);
            }
            let began = std::time::Instant::now();
            if let Err(e) = slot.open(path, write, &readers) {
                // the program says what it misses
                eprintln!("NotepadEX cannot open {} to it: {e}", path.display());
            }
            if began.elapsed().as_secs() > 0 {
                eprintln!("opened {} in {:?}", path.display(), began.elapsed());
            }
        };
        open(&mut common, &temp, true);
        for p in spec["places"].as_array().into_iter().flatten() {
            let write = p["write"] == true;
            let trees = p["trees"].as_array().into_iter().flatten();
            let trees: Vec<PathBuf> = trees.filter_map(|t| Some(t.as_str()?.into())).collect();
            let place = p["place"].as_str().unwrap_or_default();
            if p["own"] != true {
                for t in &trees {
                    open(&mut common, t, write);
                }
                continue;
            }
            // (one with something closed in it is opened in parts)
            let whole = trees.first().is_some_and(|t| t.as_os_str() == place);
            let mut slot = note(&notes, &format!("{place}|{write}|{whole}"));
            for t in &trees {
                open(&mut slot, t, write);
            }
            only.push(slot.group);
        }
    }
    let token = restricted(&only, &own)?;

    // SAFETY: no other thread runs yet.
    unsafe {
        std::env::remove_var(VARIABLE);
        for (name, value) in changes(&Value::Null, &plain(&temp)) {
            if name != VARIABLE {
                std::env::set_var(name, value);
            }
        }
        // the one of Git's two that works with such a token
        let n = std::env::var("GIT_CONFIG_COUNT").ok();
        let n = n.and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        std::env::set_var(format!("GIT_CONFIG_KEY_{n}"), "http.sslBackend");
        std::env::set_var(format!("GIT_CONFIG_VALUE_{n}"), "openssl");
        std::env::set_var("GIT_CONFIG_COUNT", (n + 1).to_string());
    }
    let (exe, mut line) = command_line(&program, args)?;
    let exe = wide(exe.as_os_str());
    // SAFETY: the structures are zeroed as documented, and every pointer
    // lives through its call.
    let process = unsafe {
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessAsUserW(
            token.0,
            exe.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED | CREATE_NO_WINDOW,
            null(),
            null(),
            &startup(),
            from_mut(&mut process),
        );
        check(ok, &format!("{} does not start", program.display()))?;
        process
    };
    wait(process)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_are_nobodys() {
        let (a, b) = (identity("a"), identity("b"));
        assert!(a.text().starts_with("S-1-5-21-"), "{}", a.text());
        assert_ne!(a.text(), b.text());
        // (no account has such a number)
        assert!(a.0.last().unwrap() >> 31 == 1);
    }
}
