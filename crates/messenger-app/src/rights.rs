//! What can be done with a chat: what its screen offers, and in which order.

/// Where a chat is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Folder { Inbox, Requests, Spam, Archived, Hidden, #[default] Other }

impl Folder {
    pub fn named(name: &str) -> Self {
        match name { "inbox" => Self::Inbox, "requests" => Self::Requests, "spam" => Self::Spam, "archived" => Self::Archived, "hidden" => Self::Hidden, _ => Self::Other }
    }

    /// Of the number Messenger has for it.
    pub fn numbered(number: i64) -> Self {
        match number { 0 => Self::Inbox, 1 => Self::Requests, 2 => Self::Spam, 3 => Self::Archived, 4 => Self::Hidden, _ => Self::Other }
    }

    /// Waiting in Message requests or Spam.
    pub fn request(self) -> bool { matches!(self, Self::Requests | Self::Spam) }
    /// Outside Chats and Archived, where nothing can be answered.
    pub fn held(self) -> bool { self.request() || self == Self::Hidden }
}

/// Java's `ChatManageFlow.Option` has them in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Offer {
    Members, Rename, Photo, Nicknames, Emoji, Theme, Mute, Archive, Unarchive, Leave, Delete, Accept, Block, Unblock, Approval, Restrict, Unrestrict, ResetInvite,
}

/// The numbers of `web_connector/manage.rs` for what an encrypted chat has only when its list says so.
const NICKNAME: i64 = 13;
const EMOJI: i64 = 14;
const THEME: i64 = 16;
const ARCHIVE: i64 = 19;
const UNARCHIVE: i64 = 20;

/// How the account stands to a chat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    pub encrypted: bool,
    /// One-to-one 1 and group 2, or 15 and 16 where it is encrypted.
    pub kind: i64,
    pub folder: Folder,
    /// The account is in it, as far as the list of members is saved, which `listed` says.
    pub member: bool,
    pub listed: bool,
    pub admin: bool,
    /// The other person is known, and is blocked or restricted.
    pub peer: bool,
    pub blocked: bool,
    pub restricted: bool,
    /// Whether admins must approve who joins is known.
    pub approval: bool,
    /// It has an invite link.
    pub invite: bool,
    /// The settings an encrypted chat has.
    pub sealed: Vec<i64>,
}

impl Standing {
    pub fn single(&self) -> bool { matches!(self.kind, 1 | 15) }
    /// A one-to-one or a group, with or without encryption.
    pub fn known(&self) -> bool { matches!((self.encrypted, self.kind), (false, 1 | 2) | (true, 15 | 16)) }
    /// A one-to-one may be saved without its members.
    fn inside(&self) -> bool { self.member || self.single() && !self.listed }
    fn has(&self, setting: i64) -> bool { !self.encrypted || self.sealed.contains(&setting) }
    /// Changes everyone sees are not offered toward a blocked person.
    pub fn open(&self) -> bool { self.known() && !self.folder.held() && self.inside() && !self.blocked }

    /// Everything the chat offers.
    pub fn offers(&self) -> Vec<Offer> {
        if !self.known() { return Vec::new(); }
        let (held, group) = (self.folder.held(), self.member && !self.single());
        let plain_admin = group && !self.encrypted && self.admin;
        // Where a person is blocked as well, the block is what shows. Nobody is newly restricted from a held chat.
        let restrict = self.peer && !self.blocked && self.single() && (self.restricted || !held);
        let delete = !self.encrypted || !self.single() || self.listed;
        let person = [
            (restrict, if self.restricted { Offer::Unrestrict } else { Offer::Restrict }),
            (self.peer, if self.blocked { Offer::Unblock } else { Offer::Block }),
        ];
        let chosen = |offers: &[(bool, Offer)]| offers.iter().filter(|offer| offer.0).map(|offer| offer.1).collect::<Vec<_>>();
        if held { return [chosen(&[(self.folder.request(), Offer::Accept), (delete, Offer::Delete)]), chosen(&person)].concat(); }
        let first = [
            (group, Offer::Members),
            (group, Offer::Rename),
            (group, Offer::Photo),
            (plain_admin && self.approval, Offer::Approval),
            // Only of a link there is: nothing here makes a first one.
            (plain_admin && self.invite, Offer::ResetInvite),
            // A group sets nicknames from its members.
            (self.single() && self.peer && self.inside() && self.has(NICKNAME), Offer::Nicknames),
            (self.open() && self.has(EMOJI), Offer::Emoji),
            (self.open() && self.has(THEME), Offer::Theme),
            (self.inside() && !self.encrypted, Offer::Mute),
            // By the folder alone: a group that was left can be put away too.
            (self.folder == Folder::Inbox && self.has(ARCHIVE), Offer::Archive),
            (self.folder == Folder::Archived && self.has(UNARCHIVE), Offer::Unarchive),
            (group, Offer::Leave),
        ];
        [chosen(&first), chosen(&person), chosen(&[(delete, Offer::Delete)])].concat()
    }

    /// What stands in place of the field to write in: of a blocked person's chat only the way back.
    pub fn instead(&self) -> Vec<Offer> {
        if self.folder.held() { return self.offers(); }
        if self.known() && self.blocked && self.peer { vec![Offer::Unblock] } else { Vec::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::{*, Offer::*};

    #[test]
    fn a_chat_offers_what_can_be_done_with_it() {
        let person = Standing { kind: 1, folder: Folder::Inbox, peer: true, ..Standing::default() };
        let group = Standing { kind: 2, folder: Folder::Inbox, member: true, listed: true, ..Standing::default() };
        assert_eq!(person.offers(), [Nicknames, Emoji, Theme, Mute, Archive, Restrict, Block, Delete]);
        assert_eq!(group.offers(), [Members, Rename, Photo, Emoji, Theme, Mute, Archive, Leave, Delete]);
        assert_eq!(Standing { admin: true, approval: true, invite: true, ..group.clone() }.offers()[3..5], [Approval, ResetInvite]);
        assert_eq!(Standing { member: false, folder: Folder::Archived, ..group.clone() }.offers(), [Unarchive, Delete]);
        assert_eq!(Standing { folder: Folder::Requests, restricted: true, ..person.clone() }.offers(), [Accept, Delete, Unrestrict, Block]);
        assert_eq!(Standing { kind: 15, encrypted: true, sealed: vec![EMOJI], ..person.clone() }.offers(), [Emoji, Restrict, Block], "one whose people are not saved cannot be deleted");
        assert!(Standing { kind: 7, ..person.clone() }.offers().is_empty());
        let blocked = Standing { blocked: true, ..person.clone() };
        assert_eq!(blocked.offers(), [Nicknames, Mute, Archive, Unblock, Delete]);
        assert_eq!((blocked.instead(), person.instead()), (vec![Unblock], vec![]));
    }
}
