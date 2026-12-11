//! Where events go, and whether this build and this process may count at
//! all (USAGE-003…USAGE-005).

use std::time::Duration;

use crate::send::SEND_EVERY;

/// PostHog's EU cloud (USAGE-004).
pub const HOST: &str = "https://eu.i.posthog.com";

/// The project's key, compiled into release builds only (USAGE-004).
const COMPILED_KEY: Option<&str> = option_env!("NODUS_POSTHOG_KEY");

/// What the build and this process's own environment say about counting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    /// Where batches go: [`HOST`], or a test's stub (`NODUS_USAGE_URL`).
    pub host: String,
    /// PostHog's project key: the compiled one, or `NODUS_USAGE_KEY` with a
    /// stub. None counts nothing (USAGE-004).
    pub key: Option<String>,
    /// `NODUS_AUTOMATION` or `CI` is set, without a stub: nothing is counted
    /// (USAGE-005).
    pub automated: bool,
    /// `DO_NOT_TRACK` is set in this process's environment (USAGE-003). The
    /// login shell's is the core's to read.
    pub do_not_track: bool,
    /// How often a batch goes: [`SEND_EVERY`], shorter for tests.
    pub every: Duration,
}

impl Setup {
    /// This process's.
    pub fn from_process() -> Self {
        Self::read(|name| std::env::var(name).ok())
    }

    /// From the variables `var` gives.
    ///
    /// USAGE-005: with `NODUS_USAGE_URL`, events go to that stub with
    /// `NODUS_USAGE_KEY` (or the compiled key), and automation and CI don't
    /// turn counting off; the switch, `DO_NOT_TRACK` and the note still do.
    pub fn read(var: impl Fn(&str) -> Option<String>) -> Self {
        let given = |name: &str| var(name).filter(|value| !value.trim().is_empty());
        let stub = given("NODUS_USAGE_URL").map(|url| url.trim().trim_end_matches('/').to_owned());
        let compiled = COMPILED_KEY.map(str::to_owned);
        let key = match stub {
            Some(_) => given("NODUS_USAGE_KEY").or(compiled),
            None => compiled,
        };
        Self {
            automated: stub.is_none() && (given("NODUS_AUTOMATION").is_some() || given("CI").is_some()),
            host: stub.unwrap_or_else(|| HOST.to_owned()),
            key: key.map(|key| key.trim().to_owned()).filter(|key| !key.is_empty()),
            do_not_track: do_not_track(var("DO_NOT_TRACK").as_deref()),
            every: SEND_EVERY,
        }
    }

    /// Whether this build and process may count, before the switch and
    /// `DO_NOT_TRACK`: it has a key, and isn't automation or CI.
    pub fn can_count(&self) -> bool {
        self.key.is_some() && !self.automated
    }
}

/// USAGE-003: `DO_NOT_TRACK` is set when it's anything but empty or `0`,
/// trimmed.
pub fn do_not_track(value: Option<&str>) -> bool {
    value
        .map(str::trim)
        .is_some_and(|value| !value.is_empty() && value != "0")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(vars: &[(&str, &str)]) -> Setup {
        Setup::read(|name| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| (*v).to_owned()))
    }

    #[test]
    fn usage_003_do_not_track_is_anything_but_empty_or_zero() {
        for (value, set) in [
            (None, false),
            (Some(""), false),
            (Some("0"), false),
            (Some(" 0 "), false),
            (Some("  "), false),
            (Some("1"), true),
            (Some("true"), true),
            (Some("yes"), true),
            (Some("00"), true),
        ] {
            assert_eq!(do_not_track(value), set, "{value:?}");
        }
        assert!(read(&[("DO_NOT_TRACK", "1")]).do_not_track);
        assert!(!read(&[("DO_NOT_TRACK", "0")]).do_not_track);
    }

    #[test]
    fn usage_004_a_build_without_a_key_never_counts() {
        // Tests are built without NODUS_POSTHOG_KEY, as every dev build is.
        assert_eq!(COMPILED_KEY, None);
        let setup = read(&[]);
        assert_eq!(setup.host, "https://eu.i.posthog.com");
        assert_eq!(setup.key, None);
        assert!(!setup.can_count());
        // A key alone doesn't count: only with a stub.
        assert!(!read(&[("NODUS_USAGE_KEY", "phc_x")]).can_count());
    }

    #[test]
    fn usage_005_automation_and_ci_turn_it_off_unless_a_stub_is_given() {
        let stub = [
            ("NODUS_USAGE_URL", " http://127.0.0.1:9/ "),
            ("NODUS_USAGE_KEY", "phc_test"),
        ];
        let setup = read(&stub);
        assert_eq!(setup.host, "http://127.0.0.1:9");
        assert_eq!(setup.key.as_deref(), Some("phc_test"));
        assert!(setup.can_count());
        for var in ["NODUS_AUTOMATION", "CI"] {
            let mut vars = stub.to_vec();
            vars.push((var, "1"));
            assert!(read(&vars).can_count(), "{var} with a stub");
            assert!(read(&[(var, "/tmp/driver.sock")]).automated, "{var}");
            assert!(!read(&[(var, "")]).automated, "{var} empty");
        }
        // A stub without a key has none.
        assert!(!read(&[("NODUS_USAGE_URL", "http://127.0.0.1:9")]).can_count());
    }
}
