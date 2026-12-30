//! What an email says, once: as text, and as a page for the clients that show
//! one (letter.html). Pages in email are as they were long ago: tables, and
//! styles on each element. Nothing is loaded from anywhere, so opening one
//! tells nobody.

use std::fmt::Write as _;

pub enum Part {
    Text(String),
    /// Something to open: what the button says, and where it leads.
    Button(&'static str, String),
    /// Names and values, one under the other.
    Facts(Vec<(&'static str, String)>),
}

pub struct Letter {
    /// Its subject as well.
    pub title: String,
    parts: Vec<Part>,
    /// Why they got it, or what to do if it wasn't them.
    foot: String,
}

impl Letter {
    pub fn new(title: &str, parts: Vec<Part>, foot: String) -> Self {
        Self { title: title.to_owned(), parts, foot }
    }

    pub fn text(&self) -> String {
        let mut text = format!("{}\n\n", self.title);
        for part in &self.parts {
            match part {
                Part::Text(line) => _ = write!(text, "{line}\n\n"),
                Part::Button(label, link) => _ = write!(text, "{label}:\n{link}\n\n"),
                Part::Facts(facts) => {
                    for (name, value) in facts {
                        _ = writeln!(text, "{name}: {value}");
                    }
                    text.push('\n');
                }
            }
        }
        _ = writeln!(text, "--\n{}", self.foot);
        text
    }

    pub fn html(&self) -> String {
        let mut body = String::new();
        for part in &self.parts {
            match part {
                Part::Text(line) => {
                    _ = writeln!(
                        body,
                        "<p class=\"text\" style=\"margin:0 0 16px;font-size:15px;line-height:23px;color:#30363d;\">{}</p>",
                        escape(line)
                    );
                }
                Part::Button(label, link) => {
                    let link = escape(link);
                    _ = writeln!(
                        body,
                        "<table role=\"presentation\" cellpadding=\"0\" cellspacing=\"0\" style=\"margin:4px 0 18px;\"><tr>\
                         <td class=\"button\" style=\"background:#08090a;\"><a href=\"{link}\" style=\"display:inline-block;\
                         padding:12px 22px;font-size:15px;font-weight:600;color:#ffffff;text-decoration:none;\">{}</a></td>\
                         </tr></table>\n\
                         <p class=\"faint\" style=\"margin:0 0 16px;font-size:12px;line-height:18px;color:#6b7280;\">Or copy \
                         this address into your browser:<br><span style=\"word-break:break-all;\">{link}</span></p>",
                        escape(label)
                    );
                }
                Part::Facts(facts) => {
                    body.push_str(
                        "<table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" \
                         style=\"margin:0 0 18px;font-size:14px;line-height:20px;\">\n",
                    );
                    for (name, value) in facts {
                        _ = writeln!(
                            body,
                            "<tr><td class=\"line faint\" width=\"90\" valign=\"top\" style=\"padding:8px 12px 8px 0;border-top:\
                             1px solid #e5e8ec;color:#6b7280;\">{}</td><td class=\"line strong\" style=\"padding:8px 0;\
                             border-top:1px solid #e5e8ec;color:#08090a;word-break:break-word;\">{}</td></tr>",
                            escape(name),
                            escape(value)
                        );
                    }
                    body.push_str("</table>\n");
                }
            }
        }
        let preview = self.parts.iter().find_map(|part| match part {
            Part::Text(line) => Some(escape(line)),
            _ => None,
        });
        // In one pass: what's put in may say {foot} itself.
        let mut page = String::new();
        let mut rest = include_str!("letter.html");
        while let Some((before, after)) = rest.split_once('{') {
            let filled = after.split_once('}').and_then(|(name, after)| {
                let value = match name {
                    "title" => escape(&self.title),
                    "preview" => preview.clone().unwrap_or_default(),
                    "body" => body.clone(),
                    "foot" => escape(&self.foot),
                    _ => return None,
                };
                Some((value, after))
            });
            page.push_str(before);
            if let Some((value, after)) = filled {
                page.push_str(&value);
                rest = after;
            } else {
                // The styles' own.
                page.push('{');
                rest = after;
            }
        }
        page + rest
    }
}

/// Machines' names and browsers are what somebody typed or sent.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_say_the_same_and_nothing_gets_in() {
        let letter = Letter {
            title: "<b>PC</b> is off".into(),
            parts: vec![
                Part::Text("On \"desk\" & {foot}".into()),
                Part::Button("Open it", "https://relay.example.com/verify/a?b=1&c=2".into()),
                Part::Facts(vec![("Server", "https://relay.example.com".into())]),
            ],
            foot: "Why you got this.".into(),
        };
        let (text, html) = (letter.text(), letter.html());
        assert!(text.contains("Open it:\nhttps://relay.example.com/verify/a?b=1&c=2\n"));
        assert!(text.contains("On \"desk\" & {foot}") && text.contains("Server: https://relay.example.com"));
        assert!(html.contains("&lt;b&gt;PC&lt;/b&gt; is off") && !html.contains("<b>"));
        assert!(html.contains("On &quot;desk&quot; &amp; {foot}"));
        assert!(html.contains("href=\"https://relay.example.com/verify/a?b=1&amp;c=2\""));
        assert_eq!(html.matches("Why you got this.").count(), 1);
        assert!(["{title}", "{preview}", "{body}", "src=", "url("].iter().all(|left| !html.contains(left)));
    }
}
