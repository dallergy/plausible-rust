//! User-agent parsing.
//! DIVERGENCE: upstream uses UAInspector (Matomo device-detector, about 30 MB of regexes).
//! The scaffold uses `woothee` (small, fast). Names are mapped to upstream's spelling where
//! known; the differential harness will decide whether a fuller parser is needed.

pub struct Ua {
    pub is_bot: bool,
    pub browser: String,
    pub browser_version: String,
    pub os: String,
    pub os_version: String,
    pub screen_size: String,
}

fn major_minor(v: &str) -> String {
    let mut it = v.split('.');
    match (it.next(), it.next()) {
        (Some(a), Some(b)) if !a.is_empty() => format!("{a}.{b}"),
        (Some(a), None) if !a.is_empty() && a != "UNKNOWN" => a.to_string(),
        _ => String::new(),
    }
}

fn browser_name(n: &str) -> &str {
    match n {
        "Internet Explorer" => "Internet Explorer",
        "Safari" => "Safari",
        "Firefox" => "Firefox",
        "Chrome" => "Chrome",
        "Edge" => "Microsoft Edge",
        "Opera" => "Opera",
        "Vivaldi" => "Vivaldi",
        "Yandex Browser" => "Yandex Browser",
        "Samsung Internet" | "SamsungBrowser" => "Samsung Browser",
        other => other,
    }
}

fn os_name(n: &str) -> &str {
    match n {
        n if n.starts_with("Windows") => "Windows",
        "Mac OSX" | "Mac OS" => "Mac",
        "iPhone" | "iPad" | "iPod" | "iOS" => "iOS",
        "Android" => "Android",
        "Linux" => "GNU/Linux",
        "ChromeOS" => "Chrome OS",
        other => other,
    }
}

fn parser() -> &'static woothee::parser::Parser {
    static P: std::sync::OnceLock<woothee::parser::Parser> = std::sync::OnceLock::new();
    P.get_or_init(woothee::parser::Parser::new)
}

pub fn parse(ua: &str) -> Ua {
    let Some(r) = parser().parse(ua) else {
        return Ua {
            is_bot: false,
            browser: String::new(),
            browser_version: String::new(),
            os: String::new(),
            os_version: String::new(),
            screen_size: String::new(),
        };
    };
    let is_bot = r.category == "crawler" || ua.contains("HeadlessChrome");
    let screen_size = match r.category {
        "smartphone" | "mobilephone" => {
            if ua.contains("iPad") || (ua.contains("Android") && !ua.contains("Mobile")) {
                "Tablet"
            } else {
                "Mobile"
            }
        }
        "pc" | "appliance" => "Desktop",
        _ => "",
    };
    let unk = |s: &str| {
        if s == "UNKNOWN" {
            String::new()
        } else {
            s.to_string()
        }
    };
    Ua {
        is_bot,
        browser: unk(browser_name(r.name)),
        browser_version: major_minor(r.version),
        os: unk(os_name(r.os)),
        os_version: major_minor(&r.os_version),
        screen_size: screen_size.to_string(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn chrome_mac() {
        let u = super::parse("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.6099.71 Safari/537.36");
        assert_eq!(u.browser, "Chrome");
        assert_eq!(u.browser_version, "120.0");
        assert_eq!(u.os, "Mac");
        assert_eq!(u.screen_size, "Desktop");
        assert!(!u.is_bot);
    }
    #[test]
    fn bot() {
        assert!(
            super::parse(
                "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)"
            )
            .is_bot
        );
    }
}
