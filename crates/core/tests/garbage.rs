//! Every parser gets damaged versions of what it expects. None may panic or run for long: what
//! they read comes from the network, from other programs and from people.
//!
//! From Smooth (GPL-3.0-only), changed since.
use smooth_core::date::Date;
use smooth_core::*;

/// Small and repeatable (xorshift).
struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn damage(seed: &str, d: &mut Dice) -> String {
    const BITS: &[&str] = &["€", "ż", "😀", "\u{0}", "\u{301}", "-", "9999999999999999999", "\"", ":", ";", "=", ",", "\n", "", " ", "0", "{", "[", "(", "^", "e", "."];
    let mut c: Vec<char> = seed.chars().collect();
    for _ in 0..1 + d.roll(4) {
        let at = d.roll(c.len() + 1);
        match d.roll(4) {
            0 => c.truncate(at),
            1 if at < c.len() => drop(c.remove(at)),
            2 if at < c.len() => {
                let to = (at + d.roll(12)).min(c.len());
                let piece: Vec<char> = c[at..to].to_vec();
                c.splice(at..at, piece);
            }
            _ => drop(c.splice(at..at, BITS[d.roll(BITS.len())].chars())),
        }
    }
    c.into_iter().collect()
}

fn feed(seeds: &[&str], f: impl FnMut(&str)) {
    feed_so_often(4000, seeds, f);
}
fn feed_so_often(times: usize, seeds: &[&str], mut f: impl FnMut(&str)) {
    let mut d = Dice(0x9E37_79B9_7F4A_7C15);
    for s in seeds {
        f(s);
        for _ in 0..times {
            f(&damage(s, &mut d));
        }
    }
}

mod damaged {
    use super::*;

    #[test]
    fn plan_limits() {
        let look = |p: usage::Plan| {
            for w in &p.windows {
                let _ = (w.current(1_782_290_000), w.runs_out(1_782_290_000), w.gone(1_782_290_000));
            }
            let _ = p.main(Default::default(), 1_782_290_000);
        };
        feed(&[r#"{"rate_limits":{"five_hour":{"used_percentage":58.2,"resets_at":1782300000},"seven_day":{"used_percentage":34,"resets_at":1782900000}},"model":{"display_name":"x"}}"#], |t| {
            usage::claude(t, 1_782_290_000).into_iter().for_each(look)
        });
        feed(&[r#"{"version":2,"samples":[{"t":1782280000000,"org":"x","u":{"fh":9,"sd":28}},{"t":1782289000000,"org":"x","u":{"fh":12,"sd":28}}]}"#], |t| {
            usage::claude_app(t, 1_782_290_000).into_iter().for_each(look)
        });
        feed(
            &[
                r#"{"displayName":"Work","driver":"cursor","instanceId":"cursor_work","enabled":true,"usageLimits":{"checkedAt":"2026-12-24T21:05:33.309Z","windows":[{"label":"Overall","usedPercent":66.6,"resetsAt":"2027-01-16T12:10:54.000Z","windowDurationMins":44640}],"resetCredits":{"availableCount":1}}}"#,
                r#"[{"name":"Budget","windows":[{"label":"Tokens","used":40,"of":200,"resets_at":"2027-02-01T00:00:00+02:00","minutes":43200}]}]"#,
            ],
            |t| usage::own(t, "file", 0).into_iter().for_each(look),
        );
        feed(&[r#"<toast><visual><image placement="appLogoOverride" hint-crop="circle" src="file:///C%3A/a%C4%85.png"/></visual></toast>"#], |t| drop(smooth_core::toast::face(t)));
        feed(&[r#"<toast activationType="protocol" launch="ms-settings:a&amp;b"><visual/></toast>"#], |t| drop(smooth_core::toast::link(t)));
        feed(
            &[
                r#"{"timestamp":"2026-12-24T10:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":81.0,"window_minutes":300,"resets_at":1782300000},"secondary":{"used_percent":61.0,"window_minutes":10080,"resets_in_seconds":4000},"plan_type":"plus"}}}"#,
            ],
            |t| drop(usage::codex(t, 0)),
        );
    }

    #[test]
    fn typed_text() {
        let today = Date::new(2026, 12, 24);
        let (mut turn, vietnamese) = (0, words::find("vi").unwrap().words());
        // Every language at every word: slower than the others here.
        feed_so_often(1000, &["Dentist at 3 pm tomorrow", "Dentysta jutro o 15:30", "Obiad w czwartek 12.00", "1h 30m", "Họp thứ bảy lúc 15h30", "明日の15時に歯医者", "nhắc tôi họp từ 3h kém 15 đến 5 rưỡi chiều thứ hai tuần sau", "2 tiếng rưỡi nữa ngày mười lăm tháng 1 năm 2027", "hop 3h chieu mai cuoi thang 5"], |t| {
            // English and one other each time, as it is used; Vietnamese has the most words of all.
            let all = words::locales();
            turn += 1;
            for say in [vec![all[0].words(), all[turn % all.len()].words()], vec![all[0].words(), vietnamese]] {
                let _ = quickadd::find(&say, t, today);
            }
            let _ = (quickadd::duration(t), quickadd::timer(t));
        });
        feed(&["Your code is 482 913", "Kod: 4829-13, ważny 5 minut", "G-482913 is your verification code"], |t| drop(codes::find(t)));
    }
}
