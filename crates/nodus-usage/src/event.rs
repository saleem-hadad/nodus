//! An event as PostHog's `/batch/` takes it (USAGE-013).

use serde_json::{Map, Value, json};

use crate::daily::Daily;
use crate::values::{Board, By, Feature, Kind, Via};

values! {
    /// The OS the app runs on.
    pub enum Os {
        Macos = "macos",
        Windows = "windows",
    }
}

values! {
    /// The chip the app was built for.
    pub enum Arch {
        Arm64 = "arm64",
        X86_64 = "x86_64",
    }
}

/// What every event says about the app and the machine it runs on
/// (USAGE-013), and nothing else: no device name, locale or screen size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// As `1.0.52`.
    pub app_version: &'static str,
    pub os: Os,
    /// The major number only: macOS's (`15`, `26`), or `10` or `11` on Windows.
    pub os_version: u32,
    pub arch: Arch,
}

impl Machine {
    /// This machine, running `app_version`. None off macOS and Windows, or
    /// on a chip or OS version that can't be told, where nothing is counted.
    pub fn current(app_version: &'static str) -> Option<Self> {
        let os = if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(windows) {
            Os::Windows
        } else {
            return None;
        };
        let arch = match std::env::consts::ARCH {
            "aarch64" => Arch::Arm64,
            "x86_64" => Arch::X86_64,
            _ => return None,
        };
        Some(Self {
            app_version,
            os,
            os_version: nodus_platform::app::os_major_version()?,
            arch,
        })
    }
}

/// One `feature_used` (USAGE-050): a feature, where it was used from, its
/// kind if it has kinds, who used it and on which board. Two uses with the
/// same values are the same for the once-a-minute rule (USAGE-012).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Use {
    pub feature: Feature,
    pub via: Via,
    pub kind: Option<Kind>,
    pub by: By,
    pub board: Board,
}

/// One of the two events (USAGE-013).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    FeatureUsed(Use),
    AppDaily(Daily),
}

impl Event {
    /// Its name.
    pub fn name(&self) -> &'static str {
        match self {
            Self::FeatureUsed(_) => "feature_used",
            Self::AppDaily(_) => "app_daily",
        }
    }

    /// Its own properties, in the spec's order.
    fn properties(&self) -> Vec<(&'static str, &'static str)> {
        match self {
            Self::FeatureUsed(u) => {
                let mut properties = vec![("feature", u.feature.as_str()), ("via", u.via.as_str())];
                if let Some(kind) = u.kind {
                    properties.push(("kind", kind.as_str()));
                }
                properties.extend([("by", u.by.as_str()), ("board", u.board.as_str())]);
                properties
            }
            Self::AppDaily(daily) => daily.properties(),
        }
    }

    /// The event as it's queued and sent (USAGE-013): recorded at `at_ms`
    /// (ms since the epoch) by install `distinct_id` on `machine`, with
    /// `uuid` so a batch sent twice counts once.
    pub fn to_json(&self, distinct_id: &str, machine: &Machine, at_ms: f64, uuid: &str) -> Value {
        let mut properties: Map<String, Value> = self
            .properties()
            .into_iter()
            .map(|(key, value)| (key.to_owned(), Value::from(value)))
            .collect();
        properties.insert("app_version".into(), Value::from(machine.app_version));
        properties.insert("os".into(), Value::from(machine.os.as_str()));
        properties.insert("os_version".into(), Value::from(machine.os_version.to_string()));
        properties.insert("arch".into(), Value::from(machine.arch.as_str()));
        properties.insert("$geoip_disable".into(), Value::Bool(true));
        json!({
            "event": self.name(),
            "distinct_id": distinct_id,
            "timestamp": timestamp(at_ms),
            "uuid": uuid,
            "properties": properties,
        })
    }
}

/// `at_ms` (ms since the epoch) as ISO 8601 in UTC, to the millisecond:
/// `2026-12-11T09:30:00.250Z`.
pub fn timestamp(at_ms: f64) -> String {
    let ms = if at_ms.is_finite() { at_ms.round() as i64 } else { 0 };
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daily::{Cards, Few, HoursOpen, Projects, Prompts, ServerProjects};

    fn mac() -> Machine {
        Machine {
            app_version: "1.0.52",
            os: Os::Macos,
            os_version: 26,
            arch: Arch::Arm64,
        }
    }

    #[test]
    fn usage_013_a_feature_used_as_posthog_takes_it() {
        let event = Event::FeatureUsed(Use {
            feature: Feature::RingPick,
            via: Via::Ring,
            kind: Some(Kind::Note),
            by: By::You,
            board: Board::Laptop,
        });
        let id = "0b7f3c1e-8f1a-4d2b-9c3e-5a6b7c8d9e0f";
        let json = event.to_json(id, &mac(), 1_796_981_400_250.0, "1c2d3e4f-0000-4000-8000-000000000001");
        assert_eq!(
            nodus_domain::json::to_string(&json).unwrap(),
            concat!(
                r#"{"event":"feature_used","distinct_id":"0b7f3c1e-8f1a-4d2b-9c3e-5a6b7c8d9e0f","#,
                r#""timestamp":"2026-12-11T09:30:00.250Z","uuid":"1c2d3e4f-0000-4000-8000-000000000001","#,
                r#""properties":{"feature":"ring_pick","via":"ring","kind":"note","by":"you","board":"laptop","#,
                r#""app_version":"1.0.52","os":"macos","os_version":"26","arch":"arm64","$geoip_disable":true}}"#
            )
        );
    }

    #[test]
    fn usage_030_a_first_app_daily_leaves_out_the_day_it_doesnt_have() {
        let daily = Daily {
            hours_open: None,
            prompts: None,
            cards: Cards::of(3),
            projects: Projects::of(1),
            server_projects: ServerProjects::of(0),
            rails: Few::of(0),
            views: Few::of(5),
        };
        let json = Event::AppDaily(daily).to_json("i", &mac(), 0.0, "u");
        assert_eq!(json["event"], "app_daily");
        assert_eq!(json["timestamp"], "1970-01-01T00:00:00.000Z");
        let keys: Vec<&str> = json["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "cards",
                "projects",
                "server_projects",
                "rails",
                "views",
                "app_version",
                "os",
                "os_version",
                "arch",
                "$geoip_disable"
            ]
        );
        let full = Daily {
            hours_open: Some(HoursOpen::of(0)),
            prompts: Some(Prompts::of(0)),
            ..daily
        };
        let json = Event::AppDaily(full).to_json("i", &mac(), 0.0, "u");
        assert_eq!(json["properties"]["hours_open"], "<1");
        assert_eq!(json["properties"]["prompts"], "0");
    }

    #[test]
    fn knows_this_machine() {
        let machine = Machine::current("1.0.52");
        if cfg!(any(target_os = "macos", windows)) {
            let machine = machine.unwrap();
            assert!(machine.os_version >= 10, "{machine:?}");
        }
    }
}
