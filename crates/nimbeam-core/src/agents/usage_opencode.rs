use crate::*;
use nimbeam_locale::mark;
use serde_json::Value;

pub const OPENCODE_USAGE: Member = Member {
    agent: Agent::OpenCode,
    account: 0,
};

const WINDOWS: [(&str, &str); 3] = [
    ("rolling", mark!("5 hours")),
    ("weekly", mark!("Week")),
    ("monthly", mark!("Month")),
];

fn window(name: &str, percent: f64, reset: i64) -> Option<Limit> {
    if !(0.0..=100.0).contains(&percent) || reset <= 0 {
        return None;
    }
    Some(Limit {
        group: "OpenCode Go".into(),
        name: name.into(),
        used: percent.round() as u64,
        reset,
        ..Default::default()
    })
}

// Direct Go responses use ISO dates. The CLI wraps its result and uses milliseconds.
pub(crate) fn opencode_limits(text: &str) -> Option<Reading> {
    let body: Value = serde_json::from_str(text).ok()?;
    let go = body.get("usage").unwrap_or(&body["data"]["go"]);
    let mut r = Reading {
        billing: Billing::Metered,
        ..Default::default()
    };
    for (field, label) in WINDOWS {
        let row = &go[field];
        if field == "monthly" && row.is_null() {
            continue;
        }
        let reset = match &row["resetsAt"] {
            Value::String(s) => reset_time(s),
            n => n.as_i64()? / 1000,
        };
        let percent = if row["status"] == "rate-limited" || row["limited"] == true {
            100.0
        } else {
            row["percent"].as_f64()?
        };
        r.limits.push(window(label, percent, reset)?);
    }
    Some(r)
}

// All projects, including other clients. Do not add this to Nimbeam's session ledger.
pub(crate) fn opencode_stats(text: &str) -> Option<(u64, u64)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let t = &v["tokens"];
    let total = [
        &t["input"],
        &t["output"],
        &t["reasoning"],
        &t["cache"]["read"],
        &t["cache"]["write"],
    ]
    .into_iter()
    .try_fold(0u64, |sum, n| sum.checked_add(n.as_u64()?))?;
    Some((total, dollars(&v, "cost")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_and_cli_go_windows() {
        let direct = r#"{"usage":{"rolling":{"percent":4.2,"resetsAt":"2027-01-01T01:00:00Z"},"weekly":{"percent":58,"resetsAt":"2027-01-04T00:00:00Z"}}}"#;
        let r = opencode_limits(direct).unwrap();
        assert_eq!(r.limits.len(), 2);
        assert_eq!(r.limits[0].reset, 1798765200);
        assert_eq!(r.limits[1].used, 58);
        let cli = r#"{"data":{"go":{"rolling":{"percent":2,"resetsAt":1798765200000},"weekly":{"limited":true,"percent":99,"resetsAt":1799020800000},"monthly":{"percent":65,"resetsAt":1800786060000}}}}"#;
        let r = opencode_limits(cli).unwrap();
        assert_eq!(r.limits[0].reset, 1798765200);
        assert_eq!(r.limits[1].used, 100);
        assert_eq!(r.limits[2].used, 65);
        assert!(opencode_limits(r#"{"data":null}"#).is_none());
    }

    #[test]
    fn stats_include_cache_once() {
        assert_eq!(
            opencode_stats(
                r#"{"tokens":{"input":1,"output":2,"reasoning":3,"cache":{"read":4,"write":5}},"cost":0.123456}"#
            ),
            Some((15, 123456))
        );
        assert!(opencode_stats("{}").is_none());
    }
}
