//! An update is offered to some computers first and to the others later, so
//! that a release with a fault reaches few people before it is noticed.
//!
//! Each computer draws its own place in that line, a new one for every
//! release. Nobody else learns of it: it is made from a random number in the
//! updater's folder, and what GitHub is asked is the same for everybody.
//!
//! The time runs from the signature of the package, because nobody can
//! install it before. Two files of a release change this. They are added and
//! removed by .github/workflows/update-stages.yml: [`EVERYBODY`] and
//! [`PAUSED`].
//!
//! All this is only about what the auto-updater does on its own.
//! ? > Update NotepadEX always has the newest release.

use super::desktop::newer;
use super::signature;
use serde_json::Value;
use sha2::Digest as _;

/// How many of 100 computers get an update, so many hours after it was signed.
const STAGES: [(i64, u32); 3] = [(0, 10), (24, 50), (48, 100)];
/// A release with this file is for all computers at once.
const EVERYBODY: &str = "updates-everybody.txt";
/// A release with this file is offered to no more computers.
const PAUSED: &str = "updates-paused.txt";

/// What decides whether it is the turn of this computer.
pub struct Turn<'a> {
    /// The random number of this computer.
    pub seed: &'a str,
    /// Seconds since 1970, in UTC.
    pub now: i64,
    /// Whether updates have to be signed.
    pub signed: bool,
    /// The version that the user asked for: it does not wait.
    pub asked: Option<&'a str>,
    /// The version that runs here was withdrawn: the next one does not wait.
    pub hurry: bool,
    /// Whether a version was withdrawn ([`super::trust`]).
    pub withdrawn: &'a dyn Fn(&str) -> bool,
}

/// The place of this computer in the line for `version`: 0 to 99.
fn place(seed: &str, version: &str) -> u32 {
    let hash = sha2::Sha256::digest(format!("{seed} {version}"));
    u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]) % 100
}

pub fn version(release: &Value) -> &str {
    let tag = release["tag_name"].as_str().unwrap_or_default();
    tag.trim_start_matches(['v', 'V'])
}

impl Turn<'_> {
    /// Whether this computer gets the release that GitHub describes. `package`
    /// names the one for this copy, when there is one.
    pub fn has_come(&self, release: &Value, package: Option<&str>) -> bool {
        let version = version(release);
        if (self.withdrawn)(version) {
            return false;
        }
        if self.asked == Some(version) {
            return true;
        }
        let assets = || release["assets"].as_array().into_iter().flatten();
        let has = |name: &str| assets().any(|a| a["name"] == name);
        if has(PAUSED) {
            return false;
        }
        let since = if self.signed {
            // the macOS packages are signed later than the others
            let signature = package.map(|p| format!("{p}.sha256{}", signature::ENDING));
            assets()
                .filter(|a| {
                    let name = a["name"].as_str().unwrap_or_default();
                    match &signature {
                        Some(s) => name == s,
                        None => name.ends_with(signature::ENDING),
                    }
                })
                .filter_map(|a| seconds(a["created_at"].as_str()?))
                .min()
        } else {
            release["published_at"].as_str().and_then(seconds)
        };
        let Some(since) = since else {
            return false;
        };
        let place = place(self.seed, version);
        has(EVERYBODY)
            || self.hurry
            || STAGES
                .iter()
                .any(|(hours, share)| self.now >= since + hours * 3600 && place < *share)
    }

    /// The newest of `releases` that this computer gets and that is newer
    /// than `current`. While a release is on its way to everybody, the others
    /// get the one before it: with a release every day, some would otherwise
    /// wait for ever.
    pub fn newest<'r>(
        &self,
        releases: &'r Value,
        current: &str,
        package: impl Fn(&str) -> Option<String>,
    ) -> Option<&'r Value> {
        newest(releases, current, |r| {
            self.has_come(r, package(version(r)).as_deref())
        })
    }
}

/// The newest of `releases` that is newer than `current` and `good`.
pub fn newest<'r>(
    releases: &'r Value,
    current: &str,
    good: impl Fn(&Value) -> bool,
) -> Option<&'r Value> {
    let mut best: Option<&Value> = None;
    for r in releases.as_array().into_iter().flatten() {
        if r["draft"] == false
            && r["prerelease"] == false
            && newer(version(r), best.map_or(current, version))
            && good(r)
        {
            best = Some(r);
        }
    }
    best
}

/// A random number for this computer. Without one it is in no early stage.
pub fn new_seed() -> Option<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(super::desktop::hex(&bytes))
}

/// `2026-12-24T18:02:57Z`, as GitHub writes a time.
pub fn seconds(time: &str) -> Option<i64> {
    let (day, clock) = time.strip_suffix('Z')?.split_once('T')?;
    Some(crate::todo::date::parse_iso(day)? * 86_400 + of_day(clock)?)
}

/// The time in the `Date` header of an answer: `Thu, 24 Dec 2026 18:02:57 GMT`.
/// The clock of this computer can be wrong.
pub fn header_seconds(date: &str) -> Option<i64> {
    let mut words = date.strip_suffix(" GMT")?.split(' ').skip(1);
    let day = words.next()?.parse().ok()?;
    let month = words.next()?;
    let mut months = crate::todo::date::MONTHS.iter();
    let month = months.position(|m| m.get(..3) == Some(month))? as u32 + 1;
    let day = crate::todo::date::day_of(words.next()?.parse().ok()?, month, day)?;
    Some(day * 86_400 + of_day(words.next()?)?)
}

/// The seconds of `18:02:57`.
fn of_day(clock: &str) -> Option<i64> {
    let mut parts = clock.split(':').map(|p| p.parse::<i64>().ok());
    let (h, m, s) = (parts.next()??, parts.next()??, parts.next()??);
    ((0..24).contains(&h) && (0..60).contains(&m) && (0..=60).contains(&s))
        .then_some(h * 3600 + m * 60 + s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const HOUR: i64 = 3600;
    const MSI: &str = "a.msi";

    fn signed_at() -> i64 {
        seconds("2026-12-24T18:00:00Z").unwrap()
    }

    /// Published at 12:00, its .msi signed at 18:00 and its .zip a day later.
    fn release(version: &str, more: &[&str]) -> Value {
        let mut assets = vec![
            json!({"name": "a.msi.sha256.minisig", "created_at": "2026-12-24T18:00:00Z"}),
            json!({"name": "a.zip.sha256.minisig", "created_at": "2026-12-25T18:00:00Z"}),
        ];
        assets.extend(more.iter().map(|n| json!({ "name": n })));
        json!({
            "tag_name": format!("v{version}"),
            "draft": false,
            "prerelease": false,
            "published_at": "2026-12-24T12:00:00Z",
            "assets": assets,
        })
    }

    fn turn(seed: &str, now: i64) -> Turn<'_> {
        Turn {
            seed,
            now,
            signed: true,
            asked: None,
            hurry: false,
            withdrawn: &|_| false,
        }
    }

    /// How many of 1000 computers get it.
    fn share(release: &Value, package: Option<&str>, now: i64) -> usize {
        (0..1000)
            .filter(|n| turn(&n.to_string(), now).has_come(release, package))
            .count()
    }

    #[test]
    fn reaches_more_computers_from_day_to_day() {
        let r = release("9.1.0", &[]);
        let at = |hours: i64| share(&r, Some(MSI), signed_at() + hours * HOUR);
        assert_eq!(at(-1), 0);
        assert!((70..130).contains(&at(0)), "{}", at(0));
        assert_eq!(at(23), at(0));
        assert!((450..550).contains(&at(24)), "{}", at(24));
        assert_eq!(at(48), 1000);
        // who had it keeps it
        for seed in (0..1000).map(|n| n.to_string()) {
            let came = |h: i64| turn(&seed, signed_at() + h * HOUR).has_come(&r, Some(MSI));
            assert!(!came(0) || came(24));
        }
        // others are first the next time
        let first = |v: &str| -> Vec<u32> {
            (0..1000)
                .filter(|n| place(&n.to_string(), v) < 10)
                .collect()
        };
        assert_ne!(first("9.1.0"), first("9.1.1"));
    }

    #[test]
    fn counts_from_the_signature_of_the_package() {
        let r = release("9.1.0", &[]);
        let later = signed_at() + 48 * HOUR;
        assert_eq!(share(&r, Some(MSI), later), 1000);
        assert!(share(&r, Some("a.zip"), later) < 600);
        assert_eq!(share(&r, Some("a.deb"), later), 0, "not signed yet");
        // a copy that has no package only hears of the release
        assert_eq!(share(&r, None, later), 1000);
        let unsigned = Turn {
            signed: false,
            ..turn("x", signed_at() + 42 * HOUR)
        };
        assert!(unsigned.has_come(&r, Some("a.deb")));
    }

    #[test]
    fn can_be_hurried_and_paused() {
        let now = signed_at();
        assert_eq!(share(&release("9.1.0", &[EVERYBODY]), Some(MSI), now), 1000);
        let later = now + 1000 * HOUR;
        let paused = release("9.1.0", &[PAUSED, EVERYBODY]);
        assert_eq!(share(&paused, Some(MSI), later), 0);
        // but not for who asked for it
        let asked = Turn {
            asked: Some("9.1.0"),
            ..turn("x", now)
        };
        assert!(asked.has_come(&paused, Some(MSI)));
        assert!(!asked.has_come(&release("9.1.1", &[PAUSED]), Some(MSI)));
    }

    #[test]
    fn a_withdrawn_release_is_for_nobody() {
        let now = signed_at() + 48 * HOUR;
        let list = json!([release("9.1.2", &[EVERYBODY]), release("9.1.1", &[])]);
        let t = Turn {
            asked: Some("9.1.2"),
            withdrawn: &|v| v == "9.1.2",
            ..turn("x", now)
        };
        let found = t.newest(&list, "9.1.0", |_| Some(MSI.into()));
        assert_eq!(found.map(version), Some("9.1.1"));
        // who has a withdrawn one gets the next at once, but not a paused one
        let hurry = |r: &Value| {
            let come = |n: &i32| {
                let seed = n.to_string();
                let t = Turn {
                    hurry: true,
                    ..turn(&seed, signed_at())
                };
                t.has_come(r, Some(MSI))
            };
            (0..100).filter(come).count()
        };
        assert_eq!(hurry(&release("9.1.1", &[])), 100);
        assert_eq!(hurry(&release("9.1.1", &[PAUSED])), 0);
    }

    #[test]
    fn the_others_get_the_release_before() {
        let mut pre = release("9.9.0", &[EVERYBODY]);
        pre["prerelease"] = true.into();
        let list = json!([
            pre,
            release("9.1.10", &[PAUSED]),
            release("9.1.2", &[]),
            release("9.1.9", &[]),
            release("9.1.1", &[]),
        ]);
        let get = |now: i64, current: &str| {
            let t = turn("x", now);
            let found = t.newest(&list, current, |_| Some(MSI.into()));
            found.map(|r| version(r).to_string())
        };
        let later = signed_at() + 48 * HOUR;
        assert_eq!(get(later, "9.1.0").as_deref(), Some("9.1.9"));
        assert_eq!(get(later, "9.1.9"), None);
        assert_eq!(get(signed_at() - 1, "9.1.0"), None);
        let error = json!({"message": "Not Found"});
        assert!(turn("x", later).newest(&error, "9.1.0", |_| None).is_none());
    }

    #[test]
    fn reads_times() {
        let t = seconds("2026-12-24T18:02:57Z").unwrap();
        assert_eq!(t, 1_798_135_377);
        assert_eq!(header_seconds("Thu, 24 Dec 2026 18:02:57 GMT"), Some(t));
        for bad in [
            "",
            "2026-12-24",
            "2026-12-24T18:02Z",
            "2026-13-24T18:02:57Z",
            "2026-12-24T25:02:57Z",
        ] {
            assert_eq!(seconds(bad), None, "{bad}");
        }
        for bad in ["", "Thu, 24 Dec 2026", "Thu, 24 Foo 2026 18:02:57 GMT"] {
            assert_eq!(header_seconds(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_computer_draws_its_own_number() {
        assert_ne!(new_seed().unwrap(), new_seed().unwrap());
    }
}
