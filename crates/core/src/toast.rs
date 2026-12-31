//! What a notification says and shows, taken from its original text (XML).
//!
//! From Smooth (GPL-3.0-only), changed since.

/// The words in it, one entry for each piece of text that is not empty.
pub fn lines(xml: &str) -> Vec<String> {
    let mut out = vec![];
    // Buttons and fields come after the visible part.
    let mut rest = &xml[..xml.find("</visual").unwrap_or(xml.len())];
    while let Some(i) = rest.find("<text") {
        rest = &rest[i + 5..];
        let Some(end) = end_of_tag(rest) else { break };
        let (tag, after) = (&rest[..end], &rest[end + 1..]);
        rest = after;
        if tag.ends_with('/') || !tag.is_empty() && !tag.starts_with(char::is_whitespace) {
            continue;
        }
        let Some(n) = after.find("</text") else { break };
        let words = match after[..n].trim().strip_prefix("<![CDATA[").and_then(|t| t.strip_suffix("]]>")) {
            Some(t) => t.trim().to_string(),
            None => plain(&after[..n]).trim().to_string(),
        };
        rest = &after[n..];
        if !words.is_empty() {
            // However a file ends its lines, XML has only one way.
            out.push(words.replace("\r\n", "\n"));
        }
    }
    out
}
/// A `>` inside of quotes does not end a tag.
fn end_of_tag(s: &str) -> Option<usize> {
    let mut quote = None;
    s.char_indices().find_map(|(i, c)| {
        match (quote, c) {
            (None, '>') => return Some(i),
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if q == c => quote = None,
            _ => {}
        }
        None
    })
}

/// A picture shown beside the words, usually whoever wrote them.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub path: String,
    pub round: bool,
}

/// The picture that stands in for the app's icon, if it is a file on this PC.
pub fn face(xml: &str) -> Option<Face> {
    let mut rest = xml;
    while let Some(i) = rest.find("<image") {
        rest = &rest[i + 6..];
        let tag = &rest[..rest.find('>')?];
        if attr(tag, "placement").is_some_and(|p| p.eq_ignore_ascii_case("appLogoOverride")) {
            let path = file(&attr(tag, "src")?)?;
            return Some(Face { path, round: attr(tag, "hint-crop").is_some_and(|c| c.eq_ignore_ascii_case("circle")) });
        }
    }
    None
}

/// Where a click on it leads, if that is an address anybody can open. Everything else in `launch` is
/// for the program that sent it.
pub fn link(xml: &str) -> Option<String> {
    let tag = toast(xml)?;
    if !attr(tag, "activationType")?.eq_ignore_ascii_case("protocol") {
        return None;
    }
    attr(tag, "launch").filter(|l| is_link(l))
}
/// Whether it says nothing about clicks. Then its program may still know it by its name (`tag_words`).
pub fn silent(xml: &str) -> bool {
    let says = |t: &str| attr(t, "activationType").is_some() || attr(t, "launch").is_some_and(|l| !l.is_empty());
    // Mostly the first tag has nothing in it at all.
    let there = xml.split("<toast").skip(1).any(|t| t.starts_with(|c: char| c.is_whitespace() || matches!(c, '>' | '/')));
    there && !toast(xml).is_some_and(says)
}
/// Windows takes no longer name for a notification.
const LONGEST_TAG: usize = 64;
/// How a program made with Electron is told that the notification of this name was clicked. It takes the words apart at
/// `&` and `=`, so a name with one of them would not arrive whole, or say something else.
pub fn tag_words(tag: &str) -> Option<String> {
    let fine = !tag.is_empty() && tag.encode_utf16().count() <= LONGEST_TAG && !tag.contains(|c: char| matches!(c, '&' | '=') || c.is_control());
    fine.then(|| format!("type=click&tag={tag}"))
}
/// A call, an alarm or a reminder: it stays until somebody answers with one of its buttons.
pub fn wants_answer(xml: &str) -> bool {
    let kind = toast(xml).and_then(|t| attr(t, "scenario"));
    kind.is_some_and(|k| ["incomingCall", "alarm"].iter().any(|n| k.eq_ignore_ascii_case(n)) || k.eq_ignore_ascii_case("reminder") && can_be_put_off(xml))
}
/// Whether there is something to choose, or Windows itself brings it up again later ("Snooze"). A website in a
/// browser is a reminder as well once it wants its message to stay until it was seen: all it has is a button to close it.
fn can_be_put_off(xml: &str) -> bool {
    let is_system = |t| attr(t, "activationType").is_some_and(|a| a.eq_ignore_ascii_case("system"));
    tags(xml, "<input").next().is_some() || tags(xml, "<action").any(is_system)
}
/// What stands in each tag that begins like this.
fn tags<'a>(xml: &'a str, begins: &'a str) -> impl Iterator<Item = &'a str> {
    xml.match_indices(begins).filter_map(move |(i, _)| {
        let rest = &xml[i + begins.len()..];
        Some(&rest[..end_of_tag(rest)?]).filter(|t| t.is_empty() || t.starts_with(|c: char| c.is_whitespace() || c == '/'))
    })
}
/// What its first tag says about all of it.
fn toast(xml: &str) -> Option<&str> {
    let rest = &xml[xml.find("<toast")? + 6..];
    Some(&rest[..end_of_tag(rest)?]).filter(|t| t.starts_with(char::is_whitespace))
}
/// `ms-settings:…` or `https://…`, but no file and nothing that starts a program by its path.
fn is_link(s: &str) -> bool {
    let Some((scheme, _)) = s.split_once(':') else { return false };
    // One letter is a drive.
    let named = scheme.len() > 1 && scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    named && !["file", "shell"].iter().any(|n| scheme.eq_ignore_ascii_case(n))
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let mut at = 0;
    loop {
        let i = at + tag[at..].find(name)?;
        at = i + name.len();
        let Some(v) = tag[at..].trim_start().strip_prefix('=').map(str::trim_start) else { continue };
        if !tag[..i].ends_with(char::is_whitespace) {
            continue;
        }
        let q = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let v = &v[1..];
        return Some(plain(&v[..v.find(q)?]));
    }
}
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').unwrap_or(0);
        let c = match rest.get(1..end).unwrap_or("") {
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            n => n.strip_prefix('#').and_then(|n| n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())).and_then(char::from_u32),
        };
        // Whatever it is instead stays as it is.
        out.push(c.unwrap_or('&'));
        rest = &rest[if c.is_some() { end + 1 } else { 1 }..];
    }
    out + rest
}
/// `C:\…` or `file:///C:/…`. Whatever would have to be fetched is left alone.
fn file(src: &str) -> Option<String> {
    let p = match src.get(..5) {
        Some(f) if f.eq_ignore_ascii_case("file:") => decode(src[5..].trim_start_matches('/')),
        _ => src.to_string(),
    };
    let p = p.replace('/', "\\");
    let b = p.as_bytes();
    (b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\').then_some(p)
}
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(c)) => {
                out.push(c);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_the_words() {
        let xml = &r#"<toast launch="a>b"><visual><binding template="ToastGeneric"><text hint-maxLines="1"> Ola &amp; Jan </text><text/><text></text>
            <image src="x"/><group><subgroup><text id='2' lang="a>b">1 &lt; 2 &#380;&#x142;&nbsp;</text></subgroup></group><text><![CDATA[a & b]]></text><text>c{end}d</text></binding></visual>
            <actions><input id="r" type="text"/><action content="x"/><text>no</text></actions></toast>"#
            .replace("{end}", "\r\n");
        assert_eq!(lines(xml), ["Ola & Jan", "1 < 2 żł&nbsp;", "a & b", "c\nd"]);
        for x in ["", "<text", "<text>", "<text>ą", "<texts>a</texts>", "<text a=\"", "<toast><visual/></toast>", "&", "<text>&</text"] {
            assert!(lines(x).iter().all(|l| l == "&"), "{x}");
        }
    }
    #[test]
    fn finds_who_wrote() {
        let f = |p: &str, round| Some(Face { path: p.into(), round });
        assert_eq!(face(r#"<toast><image placement="hero" src="C:\a.png"/><image placement="appLogoOverride" hint-crop="circle" src="C:\b &amp; c.png"/></toast>"#), f(r"C:\b & c.png", true));
        assert_eq!(face("<image src='file:///C%3A%5CTemp%5Cz%C4%85b.png' placement = 'appLogoOverride'/>"), f(r"C:\Temp\ząb.png", false));
        assert_eq!(face(r#"<image id="1" placement="appLogoOverride" src="C:\Temp/x"/>"#), f(r"C:\Temp\x", false));
    }
    #[test]
    fn finds_where_a_click_leads() {
        let to = |l: &str| Some(l.to_string());
        assert_eq!(link(r#"<toast activationType="protocol" launch="ms-settings:printers"><visual/></toast>"#), to("ms-settings:printers"));
        assert_eq!(link("<?xml version='1.0'?><toast launch='https://example.com/?a=1&amp;b=>' scenario='reminder' activationType = 'Protocol'/>"), to("https://example.com/?a=1&b=>"));
        for x in [
            "",
            "<toast",
            "<toast>",
            "<toasts activationType=\"protocol\" launch=\"a-b:c\"/>",
            // Only the program itself knows what this means.
            r#"<toast launch="ms-settings:printers"/>"#,
            r#"<toast activationType="foreground" launch="ms-settings:printers"/>"#,
            r#"<toast activationType="protocol"/>"#,
            // A button leads somewhere else than the notification.
            r#"<toast><actions><action activationType="protocol" launch="ms-settings:printers"/></actions></toast>"#,
            // Nothing that would start a program or open a file.
            r#"<toast activationType="protocol" launch=""/>"#,
            r#"<toast activationType="protocol" launch="calc.exe"/>"#,
            r#"<toast activationType="protocol" launch="C:\Windows\notepad.exe"/>"#,
            r#"<toast activationType="protocol" launch="\\server\a.exe"/>"#,
            r#"<toast activationType="protocol" launch="File:///C:/Windows/notepad.exe"/>"#,
            r#"<toast activationType="protocol" launch="shell:AppsFolder\x"/>"#,
            r#"<toast activationType="protocol" launch=" ms-settings:printers"/>"#,
            r#"<toast activationType="protocol" launch="1a:b"/>"#,
        ] {
            assert_eq!(link(x), None, "{x}");
        }
    }
    #[test]
    fn only_one_that_says_nothing_about_clicks_goes_by_its_name() {
        for x in ["<toast><visual/></toast>", "<?xml version='1.0'?><toast scenario='reminder'><visual/></toast>", "<toast launch=''/>", "<toast ><actions><action activationType='foreground' arguments='a'/></actions></toast>"] {
            assert!(silent(x), "{x}");
        }
        for x in [
            "",
            "<toasts/>",
            "<visual/>",
            "<toast launch='x'/>",
            "<toast activationType='foreground'/>",
            "<toast activationType='background' launch=''/>",
            r#"<toast activationType="protocol" launch="https://example.com/"/>"#,
            // An address that isn't opened is no reason to guess either.
            r#"<toast activationType="protocol" launch="calc.exe"/>"#,
        ] {
            assert!(!silent(x), "{x}");
        }
    }
    #[test]
    fn a_name_is_passed_on_whole_or_not_at_all() {
        assert_eq!(tag_words("8412").as_deref(), Some("type=click&tag=8412"));
        assert_eq!(tag_words("chat 7: ąę").as_deref(), Some("type=click&tag=chat 7: ąę"));
        assert!(tag_words(&"x".repeat(LONGEST_TAG)).is_some());
        for x in ["", "a&b", "a=b", "a\0", "a\nb", &"x".repeat(LONGEST_TAG + 1)] {
            assert_eq!(tag_words(x), None, "{x:?}");
        }
    }
    #[test]
    fn leaves_the_rest_alone() {
        for x in [
            "",
            "<image",
            "<image >",
            r#"<image src="C:\a.png"/>"#,
            r#"<image placement="appLogoOverride" src="https://example.com/a.png"/>"#,
            r#"<image placement="appLogoOverride" src="ms-appx:///a.png"/>"#,
            r#"<image placement="appLogoOverride" src="\\server\a.png"/>"#,
            r#"<image placement="appLogoOverride" xsrc="C:\a.png"/>"#,
            "<image placement=\"appLogoOverride\" src=\"ą",
        ] {
            assert_eq!(face(x), None, "{x}");
        }
    }

    #[test]
    fn calls_alarms_and_reminders_want_an_answer() {
        for kind in ["incomingCall", "alarm", "Alarm"] {
            assert!(wants_answer(&format!("<toast launch='a>b' scenario=\"{kind}\"><visual/></toast>")), "{kind}");
        }
        for actions in ["<input id='time' type='selection'/>", "<action content='b' arguments='a>b'/><action activationType=\"system\" arguments='snooze' content=''/>"] {
            assert!(wants_answer(&format!("<toast scenario='Reminder'><visual/><actions>{actions}</actions></toast>")), "{actions}");
        }
        assert!(!wants_answer("<toast scenario='urgent'/>") && !wants_answer("<toast><visual/></toast>"));
        // As a website in Chrome sends it.
        let close = "<action activationType='background' content='Close' arguments='system'/><action placement='contextMenu' activationType='foreground' content='Settings' arguments='1'/>";
        assert!(!wants_answer(&format!("<toast launch='0' scenario='reminder'><visual/><actions>{close}</actions></toast>")) && !wants_answer("<toast scenario='reminder'/>"));
        assert!(!wants_answer("<toast launch='scenario=alarm'><visual scenario='alarm'/></toast>") && !wants_answer(""));
    }
}
