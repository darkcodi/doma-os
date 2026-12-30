//! Message data is untrusted. Decode text only and construct fresh, typed
//! headers from the visible recipients in the reply window.

use crate::{Error, Header, Id, Message, Recipients, Result};
use lettre::message::{Mailbox, header};
use mail_parser::{HeaderName, MessageParser, MimeHeaders};

pub(crate) const MAX_REPLY: usize = 2 * 1024 * 1024;

pub(crate) fn account(address: &str) -> Result<String> {
    let address = address.trim().to_ascii_lowercase();
    if address.contains([' ', '<', '>', ',', ';'])
        || !address.is_ascii()
        || address.chars().any(char::is_control)
        || address.len() > 254
        || address.parse::<lettre::Address>().is_err()
    {
        return Err(Error::Address);
    }
    Ok(address)
}

pub(crate) fn printable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn line(s: &str) -> String {
    s.trim()
        .chars()
        .filter(|&c| printable(c))
        .take(1024)
        .collect()
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 400
        && s.bytes()
            .all(|c| c.is_ascii_graphic() && !matches!(c, b'<' | b'>' | b'"' | b'\\'))
}

fn sender(mail: &mail_parser::Message<'_>, id: Id, unread: bool, date: i64) -> Header {
    let name = mail.from().and_then(|v| v.first());
    // A display name, Reply-To, a second From field or an address repaired by
    // stripping control characters must never qualify for automatic rendering.
    let mut fields = mail.header_values(HeaderName::From);
    let only = fields.next().and_then(|value| value.as_address());
    let from = only
        .filter(|list| list.iter().count() == 1 && fields.next().is_none())
        .and_then(|list| list.first()?.address())
        .filter(|s| s.chars().all(printable))
        .map(line)
        .unwrap_or_default();
    let sender = name
        .and_then(|v| v.name())
        .map(line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| from.clone());
    let date = if date == 0 {
        mail.date()
            .filter(|d| d.is_valid())
            .map_or(0, |d| d.to_timestamp())
    } else {
        date
    };
    Header {
        id,
        sender,
        from,
        subject: line(mail.subject().unwrap_or_default()),
        date,
        unread,
    }
}

pub(crate) fn header(raw: &[u8], id: Id, unread: bool, date: i64) -> Header {
    match MessageParser::default().parse_headers(raw) {
        Some(mail) => sender(&mail, id, unread, date),
        None => Header {
            id,
            unread,
            date,
            ..Header::default()
        },
    }
}

pub(crate) fn attachments<'a>(
    mail: &'a mail_parser::Message<'_>,
) -> impl Iterator<Item = (String, &'a mail_parser::MessagePart<'a>)> {
    mail.attachments()
        .filter_map(|part| Some((line(part.attachment_name()?), part)))
        .filter(|(name, _)| !name.is_empty())
        .take(100)
}

pub(crate) fn parse(raw: &[u8], id: Id, unread: bool, date: i64) -> Result<Message> {
    let mail = MessageParser::default().parse(raw).ok_or(Error::Message)?;
    let mut message = envelope(&mail, id, unread, date);
    message.attachments = attachments(&mail).map(|(name, _)| name).collect();
    let (body, html) = body(&mail);
    message.body = body;
    message.html = html;
    Ok(message)
}

pub(crate) fn envelope(
    mail: &mail_parser::Message<'_>,
    id: Id,
    unread: bool,
    date: i64,
) -> Message {
    let header = sender(mail, id, unread, date);
    let reply_to = mail
        .reply_to()
        .or_else(|| mail.from())
        .and_then(|v| v.first())
        .and_then(|v| v.address())
        .filter(|s| s.chars().all(printable) && s.parse::<lettre::Address>().is_ok())
        .unwrap_or_default()
        .to_owned();
    let message_id = mail
        .message_id()
        .filter(|s| identifier(s))
        .unwrap_or_default()
        .to_owned();
    let references = mail
        .references()
        .as_text_list()
        .unwrap_or_default()
        .iter()
        .filter(|s| identifier(s))
        .take(64)
        .map(ToString::to_string)
        .collect();
    Message {
        header,
        reply_to,
        addresses: Recipients::parse(mail).unwrap_or_default(),
        message_id,
        references,
        ..Message::default()
    }
}

fn body(mail: &mail_parser::Message<'_>) -> (String, Option<std::sync::Arc<str>>) {
    let mut body = String::new();
    for index in &mail.text_body {
        let Some(part) = mail.part(*index) else {
            continue;
        };
        let text = match &part.body {
            mail_parser::PartType::Text(text) => std::borrow::Cow::Borrowed(text.as_ref()),
            mail_parser::PartType::Html(html) => std::borrow::Cow::Owned(crate::html::text(html)),
            _ => continue,
        };
        if !body.is_empty() {
            body.push('\n');
        }
        body.extend(
            text.chars()
                .filter(|&c| c == '\t' || c == '\n' || printable(c)),
        );
    }
    let html = mail.html_bodies().find_map(|part| match &part.body {
        mail_parser::PartType::Html(html) if !html.trim().is_empty() => Some(html.as_ref().into()),
        _ => None,
    });
    (body, html)
}

impl Header {
    /// Only a single intact From mailbox qualifies. Names and Reply-To are
    /// neither sender identities nor sources for external requests.
    pub fn sender_domain(&self) -> Option<String> {
        let address = account(&self.from).ok()?;
        let (name, domain) = address.split_once('@')?;
        (!name.is_empty() && !domain.contains('@')).then(|| domain.to_owned())
    }
}

impl Message {
    /// Match a single complete From address. Do not fold dots, remove plus
    /// tags, match domains or follow the address used for replies.
    pub fn render_sender(&self) -> Option<String> {
        self.html.as_ref()?;
        account(&self.header.from).ok()
    }

    pub(crate) fn belongs(&self, bytes: &[u8]) -> bool {
        let Some(draft) = MessageParser::default().parse_headers(bytes) else {
            return false;
        };
        if let Some(marker) = draft.header("X-Doma-Parent").and_then(|v| v.as_text()) {
            return marker == self.parent();
        }
        !self.message_id.is_empty()
            && draft.in_reply_to().as_text() == Some(self.message_id.as_str())
    }

    #[cfg(test)]
    pub(crate) fn draft_text(&self, bytes: &[u8]) -> Result<String> {
        self.draft_parts(bytes).map(|(text, _)| text)
    }

    pub(crate) fn draft_parts(&self, bytes: &[u8]) -> Result<(String, Recipients)> {
        let draft = MessageParser::default()
            .parse(bytes)
            .ok_or(Error::Message)?;
        // Never change the sending identity or drop hidden recipients,
        // attachments or other unsupported parts of an existing draft.
        let only = |field, expected: &str| {
            let mut fields = draft.header_values(field);
            let Some(list) = fields.next().and_then(|value| value.as_address()) else {
                return false;
            };
            let mut addresses = list.iter();
            addresses
                .next()
                .and_then(|a| a.address())
                .is_some_and(|a| a.eq_ignore_ascii_case(expected))
                && addresses.next().is_none()
                && fields.next().is_none()
        };
        if !self.belongs(bytes)
            || (draft.header(HeaderName::From).is_some()
                && !only(HeaderName::From, &self.header.id.account))
            || draft.header(HeaderName::Bcc).is_some()
            || draft.subject().is_some_and(|s| s != self.reply_subject())
            || draft.attachment_count() != 0
            || draft.text_body_count() != 1
        {
            return Err(Error::Complex);
        }
        let recipients = Recipients::parse(&draft)?
            .checked()
            .map_err(|_| Error::Complex)?;
        let text = draft
            .body_text(0)
            .ok_or(Error::Complex)?
            .replace("\r\n", "\n");
        Ok((text, recipients))
    }

    /// What to show above the editor and send as the subject, even when
    /// the original had no subject or is already a reply.
    pub fn reply_subject(&self) -> String {
        let subject = line(&self.header.subject);
        if subject.is_empty() {
            "Re:".into()
        } else if subject
            .get(..3)
            .is_some_and(|p| p.eq_ignore_ascii_case("re:"))
        {
            subject
        } else {
            format!("Re: {subject}")
        }
    }

    pub(crate) fn reply(&self, text: &str, draft: bool) -> Result<lettre::Message> {
        if self.reply_to.parse::<lettre::Address>().is_err() {
            return Err(Error::Recipient);
        }
        self.reply_to_people(text, draft, &self.recipients(false))
    }

    pub(crate) fn reply_to_people(
        &self,
        text: &str,
        draft: bool,
        people: &Recipients,
    ) -> Result<lettre::Message> {
        if text.len() > MAX_REPLY {
            return Err(Error::TooLarge);
        }
        if !draft && text.trim().is_empty() {
            return Err(Error::Empty);
        }
        let from = self.header.id.account.parse().map_err(|_| Error::Address)?;
        let people = people.checked()?;
        let mut reply = lettre::Message::builder()
            .from(Mailbox::new(None, from))
            .message_id(None)
            .subject(self.reply_subject())
            .header(header::ContentType::TEXT_PLAIN)
            .header(header::ContentTransferEncoding::Base64);
        for email in people.to.split(", ") {
            reply = reply.to(Mailbox::new(
                None,
                email.parse().map_err(|_| Error::Recipient)?,
            ));
        }
        for email in people.cc.split(", ").filter(|v| !v.is_empty()) {
            reply = reply.cc(Mailbox::new(
                None,
                email.parse().map_err(|_| Error::Recipient)?,
            ));
        }
        if identifier(&self.message_id) {
            let parent = format!("<{}>", self.message_id);
            let mut refs = parent.clone();
            for id in self.references.iter().rev().filter(|s| identifier(s)) {
                if refs.len() + id.len() > 900 {
                    break;
                }
                refs = format!("<{id}> {refs}");
            }
            reply = reply.in_reply_to(parent).references(refs);
        }
        if draft {
            // A stable key lets two installations find the same unfinished
            // reply, even for messages without an RFC 5322 Message-ID.
            reply = reply.raw_header(header::HeaderValue::new(
                header::HeaderName::new_from_ascii_str("X-Doma-Parent"),
                self.parent(),
            ));
        }
        reply.body(text.to_owned()).map_err(|_| Error::Message)
    }

    pub(crate) fn parent(&self) -> String {
        use sha2::{Digest, Sha256};
        let id = &self.header.id;
        let source = if self.message_id.is_empty() {
            if id.all_mail {
                format!("all-{}-{}", id.validity, id.uid)
            } else {
                format!("{}-{}", id.validity, id.uid)
            }
        } else {
            self.message_id.clone()
        };
        hex::encode(Sha256::digest(format!("{}\n{source}", id.account)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> Id {
        Id {
            all_mail: false,
            account: "second@gmail.com".into(),
            validity: 90,
            uid: 5,
        }
    }

    #[test]
    fn the_subject_in_the_editor_is_the_one_that_arrives() {
        for (original, expected) in [
            ("", "Re:"),
            ("Hello", "Re: Hello"),
            ("  RE: Hello ", "RE: Hello"),
            ("茶", "Re: 茶"),
        ] {
            let mut letter = Message {
                reply_to: "team@example.org".into(),
                ..Message::default()
            };
            letter.header.id = id();
            letter.header.subject = original.into();
            assert_eq!(letter.reply_subject(), expected);
            let raw = letter.reply("See you", false).unwrap().formatted();
            let sent = MessageParser::default().parse(&raw).unwrap();
            assert_eq!(sent.subject(), Some(expected));
        }
    }

    #[test]
    fn plain_text_wins_and_reply_has_one_recipient_and_the_right_parent() {
        let mail = concat!(
            "From: =?utf-8?q?L=C3=A9a?= <lea@example.org>\r\n",
            "Reply-To: Work <team@example.com>\r\n",
            "Cc: boss@example.org\r\n",
            "Subject: =?utf-8?Q?Re=3A_caf=C3=A9?=\r\n",
            "Message-ID: <two@example.org>\r\n",
            "References: <one@example.org>\r\n",
            "Content-Type: multipart/alternative; boundary=abc\r\n\r\n",
            "--abc\r\nContent-Type: text/plain; charset=iso-8859-1\r\n",
            "Content-Transfer-Encoding: quoted-printable\r\n\r\nCaf=E9\r\n",
            "--abc\r\nContent-Type: text/html\r\n\r\n<p>other</p>\r\n--abc--\r\n"
        );
        let view = parse(mail.as_bytes(), id(), true, 105).unwrap();
        assert_eq!(view.header.sender, "Léa");
        assert_eq!(view.header.subject, "Re: café");
        assert_eq!(view.header.date, 105);
        assert_eq!(view.header, header(mail.as_bytes(), id(), true, 105));
        assert_eq!(view.body.trim(), "Café");
        assert_eq!(view.html.as_deref().unwrap().trim(), "<p>other</p>");
        assert!(
            !serde_json::to_string(&view)
                .unwrap()
                .contains("<p>other</p>")
        );
        let reply = view.reply("Tea instead?\nThank you!", false).unwrap();
        assert_eq!(reply.envelope().from().unwrap().to_string(), id().account);
        assert_eq!(reply.envelope().to().len(), 1);
        assert_eq!(reply.envelope().to()[0].to_string(), "team@example.com");
        let bytes = reply.formatted();
        let sent = MessageParser::default().parse(&bytes).unwrap();
        assert_eq!(sent.subject(), Some("Re: café"));
        assert_eq!(sent.in_reply_to().as_text(), Some("two@example.org"));
        assert_eq!(
            sent.references().as_text_list().unwrap(),
            &["one@example.org", "two@example.org"]
        );
        assert!(sent.header("X-Doma-Parent").is_none());
    }

    #[test]
    fn html_only_mail_keeps_the_link_destination_in_selectable_text() {
        let raw = concat!(
            "From: Birch Press <shop@birch.example>\r\n",
            "Content-Type: text/html\r\n\r\n",
            "<a href='https://dispatch.example/receipt?a=1&amp;b=2'>Download receipt</a>"
        );
        let mail = parse(raw.as_bytes(), id(), false, 0).unwrap();
        assert!(mail.html.is_some());
        assert_eq!(
            mail.body,
            "Download receipt <https://dispatch.example/receipt?a=1&b=2>"
        );
    }

    #[test]
    fn only_readable_text_and_a_name_survive_an_html_message_with_an_attachment() {
        let mail = concat!(
            "From: Alice <a@example.org>\r\n",
            "Content-Type: multipart/mixed; boundary=part\r\n\r\n",
            "--part\r\nContent-Type: text/html\r\n\r\n",
            "<head><style>secret</style></head><p>Today &amp; tomorrow</p>",
            "<img src='https://example.org/tracking'><script>hidden</script>\r\n",
            "--part\r\nContent-Type: application/octet-stream\r\n",
            "Content-Disposition: attachment; filename=\"board.pdf\"\r\n\r\nbytes\r\n",
            "--part--\r\n"
        );
        let msg = parse(mail.as_bytes(), id(), false, 0).unwrap();
        assert_eq!(msg.body.trim(), "Today & tomorrow");
        assert_eq!(msg.attachments, ["board.pdf"]);
        assert_eq!(msg.reply_to, "a@example.org");
    }

    #[test]
    fn a_gmail_draft_cannot_silently_lose_an_alias_recipient_or_subject() {
        let letter = parse(
            b"From: team@example.com\r\nMessage-ID: <a@example.com>\r\nSubject: Meeting\r\n\r\nWhen?",
            id(), false, 0,
        ).unwrap();
        let draft = |extra: &str| {
            let raw = format!(
                "In-Reply-To: <a@example.com>\r\nTo: Team <team@example.com>\r\n{extra}\r\nMonday"
            );
            letter.draft_text(raw.as_bytes())
        };
        assert_eq!(
            draft("From: Me <second@gmail.com>\r\nSubject: Re: Meeting\r\n").unwrap(),
            "Monday"
        );
        for extra in [
            "From: alias@example.com\r\n",
            "To: friend@example.com\r\n",
            "Bcc: friend@example.com\r\n",
            "Subject: Another subject\r\n",
        ] {
            assert_eq!(draft(extra), Err(Error::Complex));
        }
    }

    #[test]
    fn untrusted_values_cannot_add_a_header_or_a_recipient() {
        assert_eq!(account(" A+B@GMAIL.COM ").unwrap(), "a+b@gmail.com");
        for bad in [
            "a",
            "a@gmail.com\r\nb@c.de",
            "one <two@abc.de>",
            "a@example.org,b@example.org",
        ] {
            assert_eq!(account(bad), Err(Error::Address));
        }
        let mut msg = Message {
            header: Header {
                id: id(),
                subject: "Hey\r\nBcc: someone@example.org".into(),
                ..Header::default()
            },
            message_id: "a@b>\r\nCc: hidden@example.org".into(),
            reply_to: "just@example.org".into(),
            ..Message::default()
        };
        let sent = msg.reply("Hello", false).unwrap();
        let formatted = String::from_utf8(sent.formatted()).unwrap();
        assert!(!formatted.contains("\r\nBcc:"));
        assert!(!formatted.contains("\r\nCc:"));
        msg.reply_to = "one@example.org,two@example.org".into();
        assert_eq!(msg.reply("Hello", false).unwrap_err(), Error::Recipient);
    }
}
