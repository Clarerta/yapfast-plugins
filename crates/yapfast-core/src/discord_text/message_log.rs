//! The message log: messages deleted while Yapfast watched, and the versions
//! an edit replaced, kept in the timeline and on disk. Only what the gateway
//! brought can be logged: a message deleted while Yapfast was closed, or
//! before it came, can't be shown.

use std::collections::{BTreeMap, HashMap, HashSet};

use yapfast_discord::cache::{LogEdit, LogEntry};
use yapfast_discord::message::Message;

use crate::chat::MessageLogSettings;

/// How many messages the log remembers for channels that aren't open, so a
/// deletion that comes after its message can still keep it.
const SEEN: usize = 50_000;
/// The most channels whose entries are held in memory; the least lately
/// touched go, and come back from disk when opened.
const CHANNELS: usize = 300;
/// The most earlier versions kept of one message.
const EDITS: usize = 20;

/// The log: a short memory of every message seen lately, and the entries
/// kept of the channels they came from.
#[derive(Default)]
pub struct MessageLog {
    settings: MessageLogSettings,
    /// This account's id, to tell its own messages.
    me: String,
    /// Messages seen lately, by snowflake, so a deletion has one to keep.
    seen: BTreeMap<u64, Message>,
    /// The entries kept, by channel and snowflake.
    entries: HashMap<String, BTreeMap<u64, LogEntry>>,
    /// When each channel's entries last changed, to keep the newest.
    touched: HashMap<String, u64>,
    /// Channels whose entries changed since they last went to disk.
    dirty: HashSet<String>,
}

impl MessageLog {
    pub fn settings(&self) -> MessageLogSettings {
        self.settings
    }

    pub fn enabled(&self) -> bool {
        self.settings.enabled
    }

    /// Takes new settings; whether they differ from the old.
    pub fn set_settings(&mut self, settings: MessageLogSettings) -> bool {
        if self.settings == settings {
            return false;
        }
        self.settings = settings;
        true
    }

    pub fn set_me(&mut self, me: &str) {
        if !me.is_empty() {
            self.me = me.to_owned();
        }
    }

    /// Whether the log keeps `message`, by the settings and its author.
    fn wanted(&self, message: &Message) -> bool {
        self.settings.enabled
            && !(self.settings.ignore_own && !self.me.is_empty() && message.author_id == self.me)
            && !(self.settings.ignore_bots && message.bot)
    }

    /// Remembers a message the gateway brought, in case it's deleted before
    /// its channel opens again.
    pub fn remember(&mut self, message: &Message) {
        if !self.settings.enabled || !self.wanted(message) {
            return;
        }
        self.seen.insert(message.order(), message.clone());
        while self.seen.len() > SEEN {
            self.seen.pop_first();
        }
    }

    /// The last version seen of a message, if it's remembered.
    pub fn known(&self, order: u64) -> Option<&Message> {
        self.seen.get(&order)
    }

    /// The entries kept of `channel`, from memory, or from disk when none
    /// are held; loaded ones stay in memory, so a later deletion keeps them.
    pub fn entries_for(&mut self, channel: &str) -> Vec<LogEntry> {
        if let Some(entries) = self.entries.get(channel) {
            return entries.values().cloned().collect();
        }
        let loaded = yapfast_discord::cache::logged_messages(channel);
        let entries: BTreeMap<u64, LogEntry> = loaded
            .iter()
            .map(|entry| (entry.message.order(), entry.clone()))
            .collect();
        self.touched.insert(channel.to_owned(), now());
        self.entries.insert(channel.to_owned(), entries);
        self.keep_channels();
        loaded
    }

    /// Keeps `message`, which Discord deleted, with the text it had.
    pub fn deleted(&mut self, channel: &str, message: Message) {
        if !self.wanted(&message) {
            return;
        }
        let at = now();
        let order = message.order();
        {
            let entry = self.entry(channel, order);
            entry.deleted = true;
            entry.message = message;
            entry.at = at;
        }
        self.touch(channel, at);
    }

    /// Keeps `old`, which the edit to `new` replaced.
    pub fn edited(&mut self, old: Message, new: &Message) {
        if !self.wanted(new) {
            return;
        }
        // Discord updates messages for embeds and reactions too; only what
        // the timeline shows counts as an earlier version.
        if old.content == new.content
            && old.attachments == new.attachments
            && old.embeds == new.embeds
            && old.components == new.components
        {
            return;
        }
        let at = now();
        let channel = new.channel_id.clone();
        {
            let entry = self.entry(&channel, new.order());
            if entry.message.id.is_empty() {
                entry.message = old.clone();
            }
            entry.edits.push(LogEdit { message: old, at });
            if entry.edits.len() > EDITS {
                entry.edits.remove(0);
            }
            entry.message = new.clone();
            entry.at = at;
        }
        self.touch(&channel, at);
        self.remember(new);
    }

    /// Forgets what was kept of `order` in `channel`, in memory and on disk
    /// the next time it's saved; whether anything went.
    pub fn forget(&mut self, channel: &str, order: u64) -> bool {
        let Some(entries) = self.entries.get_mut(channel) else {
            return false;
        };
        let Some(entry) = entries.remove(&order) else {
            return false;
        };
        // A deleted message isn't seen again, so a repeated deletion can't
        // bring it back; a live one stays seen, so a later edit still keeps
        // the version it replaces.
        if entry.deleted {
            self.seen.remove(&order);
        }
        self.touch(channel, now());
        true
    }

    /// The channels whose entries changed, with what to write. Called off
    /// the async threads, as writing takes a while.
    pub fn take_dirty(&mut self) -> Vec<(String, Vec<LogEntry>)> {
        let channels: Vec<String> = self.dirty.drain().collect();
        let mut saved = Vec::with_capacity(channels.len());
        for channel in channels {
            if let Some(entries) = self.entries.get(&channel) {
                saved.push((channel, entries.values().cloned().collect()));
            }
        }
        saved
    }

    fn entry(&mut self, channel: &str, order: u64) -> &mut LogEntry {
        self.entries
            .entry(channel.to_owned())
            .or_default()
            .entry(order)
            .or_default()
    }

    fn touch(&mut self, channel: &str, at: u64) {
        self.touched.insert(channel.to_owned(), at);
        self.dirty.insert(channel.to_owned());
        self.keep_channels();
    }

    /// Lets go of the least lately changed channels while their entries take
    /// more than [`CHANNELS`], never one waiting to be written.
    fn keep_channels(&mut self) {
        while self.entries.len() > CHANNELS {
            let oldest = self
                .touched
                .iter()
                .filter(|(channel, _)| !self.dirty.contains(*channel))
                .min_by_key(|(_, at)| **at)
                .map(|(channel, _)| channel.clone());
            let Some(channel) = oldest else {
                return;
            };
            self.entries.remove(&channel);
            self.touched.remove(&channel);
        }
    }
}

/// This moment, in Unix seconds.
pub(super) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: u64, channel: &str, author: &str, content: &str) -> Message {
        Message {
            id: id.to_string(),
            channel_id: channel.to_owned(),
            author_id: author.to_owned(),
            author: author.to_owned(),
            content: content.to_owned(),
            bot: author == "bot",
            ..Default::default()
        }
    }

    #[test]
    fn a_deleted_message_keeps_its_last_text_and_versions() {
        let mut log = MessageLog::default();
        log.set_settings(MessageLogSettings {
            enabled: true,
            ..Default::default()
        });
        let first = message(10, "1", "me", "first");
        let second = message(11, "1", "me", "second");
        log.remember(&second);
        log.edited(first, &second);
        log.deleted("1", second.clone());
        let entries = log.entries_for("1");
        assert_eq!(entries.len(), 1);
        assert!(entries[0].deleted);
        assert_eq!(entries[0].message.content, "second");
        assert_eq!(entries[0].edits.len(), 1);
        assert_eq!(entries[0].edits[0].message.content, "first");
    }

    #[test]
    fn forgetting_an_entry_takes_it_from_memory_and_disk() {
        let mut log = MessageLog::default();
        log.set_settings(MessageLogSettings {
            enabled: true,
            ..Default::default()
        });
        log.deleted("1", message(10, "1", "other", "deleted"));
        assert_eq!(log.entries_for("1").len(), 1);
        assert!(log.forget("1", 10));
        assert!(log.entries_for("1").is_empty());
        assert_eq!(log.take_dirty(), vec![("1".to_owned(), Vec::new())]);
        assert!(!log.forget("1", 10), "already gone");
    }

    #[test]
    fn an_update_that_changes_only_embeds_is_not_a_version() {
        let mut log = MessageLog::default();
        log.set_settings(MessageLogSettings {
            enabled: true,
            ..Default::default()
        });
        let old = message(10, "1", "me", "same");
        let mut new = old.clone();
        new.edited = true;
        log.edited(old, &new);
        assert!(log.entries_for("1").is_empty());
    }

    #[test]
    fn own_and_bots_are_left_out_when_asked() {
        let mut log = MessageLog {
            settings: MessageLogSettings {
                enabled: true,
                ignore_own: true,
                ignore_bots: true,
            },
            me: "me".into(),
            ..Default::default()
        };
        log.deleted("1", message(10, "1", "me", "mine"));
        log.deleted("1", message(11, "1", "bot", "a bot's"));
        log.deleted("1", message(12, "1", "other", "theirs"));
        let entries = log.entries_for("1");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].message.content, "theirs");
    }

    #[test]
    fn a_disabled_log_keeps_nothing() {
        let mut log = MessageLog {
            settings: MessageLogSettings {
                enabled: false,
                ..MessageLogSettings::default()
            },
            ..Default::default()
        };
        log.deleted("1", message(10, "1", "other", "deleted"));
        assert!(log.entries_for("1").is_empty());
    }
}
