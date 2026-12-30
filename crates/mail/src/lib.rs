//! A separate Gmail inbox for each address. All network work belongs on the
//! Mail worker, away from the window's event loop. Messages open as text.
//! Fetching one, or beginning a reply, never sets its read flag.

mod attachment;
pub use attachment::Attachment;
mod draft;
mod gmail;
pub use gmail::MailSync;
mod google;
mod html;
pub use html::destination;
mod index;
pub use index::{MailIndex, SearchHit, SearchProgress, SearchRecord, SearchResults, SearchState};
mod mail;
pub use mail::Mail;
mod message;
mod pictures;
pub use pictures::{CachedPicture, PictureCache};
mod recipients;
pub use recipients::Recipients;
mod storage;
pub use google::{Cancel, Google};
pub use storage::logo_folder;

use serde::{Deserialize, Serialize};

/// A number in one particular incarnation of one account's folder. Never
/// send a command about an old number after Gmail has renumbered the folder.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub struct Id {
    /// Older inbox lists and unfinished replies have no folder field.
    #[serde(default)]
    pub all_mail: bool,
    pub account: String,
    pub validity: u32,
    pub uid: u32,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Header {
    pub id: Id,
    pub sender: String,
    pub from: String,
    pub subject: String,
    /// Seconds after 1970-01-01 UTC, or zero if no date could be found.
    pub date: i64,
    pub unread: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Inbox {
    /// Newest first. Earlier pages follow the same order.
    pub messages: Vec<Header>,
    pub total: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub header: Header,
    pub body: String,
    /// The optional alternative goes only to the isolated renderer. Never
    /// put active markup in saved drafts or in the window's text controls.
    #[serde(skip)]
    pub html: Option<std::sync::Arc<str>>,
    /// One address. No reply if empty.
    pub reply_to: String,
    /// The original's visible To and Cc, for Reply all.
    #[serde(default)]
    pub addresses: Recipients,
    pub message_id: String,
    pub references: Vec<String>,
    /// Names for display only, never paths.
    pub attachments: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub text: String,
    pub recipients: Option<Recipients>,
    /// Gmail's version, when both changed while the computer was offline.
    pub conflict: Option<String>,
    pub other_recipients: Option<Recipients>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    /// The inbox can still offer Mark as read if Gmail accepted the reply
    /// but did not confirm updating the flags of the original.
    pub read_failed: bool,
    /// A problem with the read flag or the draft after Gmail accepted the
    /// message. Sending it again would send two copies.
    pub warning: Option<String>,
}

pub type Result<T> = std::result::Result<T, Error>;

/// No server text, browser addresses, message contents or credentials in
/// errors. The window can show these as they stand.
#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("Enter the email address of your Google account.")]
    Address,
    #[error("Enter the 16 characters of a Google app password.")]
    Password,
    #[error("Gmail refused the sign-in. Check the address and sign in again.")]
    SignIn,
    #[error("Mail couldn't open the saved passwords. Sign out of Doma and sign in again.")]
    Keyring,
    #[error("Mail couldn't reach Gmail. Check the connection and try again.")]
    Offline,
    #[error("Gmail couldn't make this change. Refresh the inbox and try again.")]
    Rejected,
    #[error("Mail couldn't verify the secure connection to Gmail.")]
    Secure,
    #[error("This computer needs a Google desktop client to sign in with a browser.")]
    GoogleClient,
    #[error("The Google sign-in ended before it was complete.")]
    Cancelled,
    #[error("Mail couldn't read or save its files on this computer.")]
    Storage,
    #[error("This account is no longer in Mail.")]
    Account,
    #[error("This message is no longer in the inbox. Refresh to see what changed.")]
    Changed,
    #[error("Mail couldn't read this message. You can still open it in Gmail.")]
    Message,
    #[error("This message is too large to open here. You can still read it in Gmail.")]
    TooLarge,
    #[error("Mail can't open this attachment. You can still open it in Gmail.")]
    UnsupportedAttachment,
    #[error("Mail couldn't render this message safely. Showing plain text.")]
    Render,
    #[error("Check To and Cc. Use each email address once, separated by commas.")]
    Recipient,
    #[error("Write a reply before you send it.")]
    Empty,
    #[error("The draft changed in Gmail. Open the reply again to choose which copy to keep.")]
    Conflict,
    #[error("Mail can't keep all the details of this draft. Finish it in Gmail.")]
    Complex,
    #[error("Gmail didn't accept the reply. Your draft is still on this computer.")]
    Refused,
    #[error("Mail lost the connection while sending. Check Sent in Gmail before sending again.")]
    Unconfirmed,
}

#[cfg(test)]
mod tests;
