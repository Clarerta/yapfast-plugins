//! The open channel and those open lately, and who is typing in them.

use super::*;
use std::{collections::VecDeque, sync::Mutex};

/// Decoded previews shared by all recent channels. Active rows hold their
/// own handles; closing a channel leaves only this bounded cache owning pixels.
#[derive(Default)]
pub(super) struct PreviewCache {
    pictures: VecDeque<(String, Arc<Picture>)>,
    bytes: usize,
    last_use: Option<Instant>,
}

pub(super) const PREVIEW_CACHE_BYTES: usize = 8 * 1024 * 1024;
// A quick reverse scroll gets the whole cache. After two minutes with no
// preview traffic keep the most recent 2 MiB of spare pictures as well as
// everything still in use.
const PREVIEW_IDLE: Duration = Duration::from_secs(120);
const IDLE_SPARES: usize = 2 * 1024 * 1024;
pub(super) type SharedPreviews = Arc<Mutex<PreviewCache>>;

impl PreviewCache {
    pub(super) fn get(&mut self, url: &str) -> Option<Arc<Picture>> {
        let index = self.pictures.iter().position(|(key, _)| key == url)?;
        let kept = self.pictures.remove(index).unwrap();
        let picture = kept.1.clone();
        self.last_use = Some(Instant::now());
        self.pictures.push_back(kept);
        Some(picture)
    }

    pub(super) fn insert(&mut self, url: String, picture: Arc<Picture>) {
        if let Some(index) = self.pictures.iter().position(|(key, _)| key == &url) {
            self.bytes -= self.pictures.remove(index).unwrap().1.rgba.len();
        }
        let bytes = picture.rgba.len();
        if bytes > PREVIEW_CACHE_BYTES {
            return;
        }
        while self.bytes + bytes > PREVIEW_CACHE_BYTES {
            self.bytes -= self.pictures.pop_front().unwrap().1.rgba.len();
        }
        self.bytes += bytes;
        self.pictures.push_back((url, picture));
        self.last_use = Some(Instant::now());
    }

    fn trim_idle<'a>(&mut self, now: Instant, displayed: impl Iterator<Item = &'a Arc<Picture>>) {
        if self.bytes <= IDLE_SPARES
            || !self
                .last_use
                .is_some_and(|last| now.duration_since(last) >= PREVIEW_IDLE)
        {
            return;
        }
        self.last_use = None;
        // A renderer handle owns the picture too, even after its row
        // leaves the viewport. It goes on the next sync once we let go.
        // Look at the actual rows, only once when the cache goes idle.
        let active: HashSet<_> = displayed.map(Arc::as_ptr).collect();
        let mut spare = 0;
        let mut first = self.pictures.len();
        for (_, picture) in self.pictures.iter().rev() {
            if !active.contains(&Arc::as_ptr(picture)) {
                spare += picture.rgba.len();
                if spare > IDLE_SPARES {
                    break;
                }
            }
            first -= 1;
        }
        let mut index = 0;
        self.pictures.retain(|(_, picture)| {
            let keep = index >= first || active.contains(&Arc::as_ptr(picture));
            index += 1;
            if !keep {
                self.bytes -= picture.rgba.len();
            }
            keep
        });
    }
}

/// The open channel and those open lately, kept so going back to one shows
/// it at once. Closed channels follow live events too, and the latest page
/// loads again when one opens, for what they missed.
#[derive(Default)]
pub struct Channels {
    pub(super) open: Option<OpenChannel>,
    /// A thread shown beside the open channel, kept as live as it.
    pub(super) aside: Option<OpenChannel>,
    /// Newest last.
    pub(super) recent: Vec<OpenChannel>,
    /// What deleted messages and earlier versions the person asked to keep.
    pub(super) log: super::MessageLog,
    pub(super) previews: SharedPreviews,
    /// Who is typing in each channel, by user id, with their name and until when.
    pub(super) typing: HashMap<String, HashMap<String, (String, Instant)>>,
    /// Earliest scheduled check. An extension can leave it earlier than the
    /// next expiry, so a wake checks current deadlines before publishing.
    pub(super) typing_deadline: Option<Instant>,
    /// Where this account last told Discord it's typing, and when.
    pub(super) typed: Option<(String, Instant)>,
    /// Counts member searches, so one typed over before it went is dropped.
    pub(super) searches: Arc<std::sync::atomic::AtomicU64>,
}

/// How long a member search waits for more typing before it goes to Discord.
pub(super) const SEARCH_PAUSE: Duration = Duration::from_millis(300);

fn publish_typing(room: &str, mut names: Vec<String>, events: &UnboundedSender<Event>) {
    names.sort();
    let _ = events.send(Event::Typing {
        room: room.to_owned(),
        names,
    });
}

impl Channels {
    pub(super) fn release_previews(&self) {
        let cached = std::mem::take(&mut *self.previews.lock().unwrap_or_else(|p| p.into_inner()));
        drop(cached);
    }

    pub(super) fn started_typing(
        &mut self,
        room: &str,
        user: &str,
        name: &str,
        until: Instant,
        events: &UnboundedSender<Event>,
    ) {
        self.typing
            .entry(room.to_owned())
            .or_default()
            .insert(user.to_owned(), (name.to_owned(), until));
        self.typing_deadline = Some(self.typing_deadline.map_or(until, |next| next.min(until)));
        self.typing_changed(room, events);
    }

    /// Forgets who stopped typing in `room`, and says who still is.
    pub(super) fn typing_changed(&mut self, room: &str, events: &UnboundedSender<Event>) {
        let now = Instant::now();
        let mut names = Vec::new();
        if let Some(typing) = self.typing.get_mut(room) {
            typing.retain(|_, (_, until)| *until > now);
            names = typing.values().map(|(name, _)| name.clone()).collect();
            if typing.is_empty() {
                self.typing.remove(room);
            }
        }
        if self.typing.is_empty() {
            self.typing_deadline = None;
        }
        publish_typing(room, names, events);
    }

    pub(super) fn expire_typing(&mut self, now: Instant, events: &UnboundedSender<Event>) {
        self.typing.retain(|room, typing| {
            let previous = typing.len();
            typing.retain(|_, (_, until)| *until > now);
            if typing.len() != previous {
                publish_typing(
                    room,
                    typing.values().map(|(name, _)| name.clone()).collect(),
                    events,
                );
            }
            !typing.is_empty()
        });
        self.typing_deadline = self
            .typing
            .values()
            .flat_map(|typing| typing.values().map(|(_, until)| *until))
            .min();
    }

    pub(super) fn close(&mut self) {
        let channel = self.open.take();
        self.keep(channel);
    }

    /// Stops showing the thread beside the open channel.
    pub(super) fn close_aside(&mut self) {
        let channel = self.aside.take();
        self.keep(channel);
    }

    /// Keeps a channel that closed among the recent ones.
    fn keep(&mut self, channel: Option<OpenChannel>) {
        if let Some(mut channel) = channel {
            channel.shelve();
            self.recent.push(channel);
            self.trim_recent();
        }
    }

    fn trim_recent(&mut self) {
        while self.recent.len() > KEPT_CHANNELS
            && let Some(index) = self
                .recent
                .iter()
                .position(|channel| !channel.has_split_send())
        {
            let mut gone = self.recent.remove(index);
            save(gone.take_changes());
        }
    }

    pub(super) fn take_in(&mut self, channel: &mut OpenChannel) {
        if !self.log.enabled() {
            channel.drop_log();
            return;
        }
        channel.keep_deleted = true;
        let entries = self.log.entries_for(&channel.channel);
        channel.merge_log(entries);
    }

    /// Applies a live event to the closed channels. Each keeps only its
    /// newest messages, as on closing; a busy one would otherwise grow for
    /// the whole session.
    pub(super) fn follow(&mut self, event: &Live) {
        let keep_deleted = self.log.enabled();
        for kept in &mut self.recent {
            kept.keep_deleted = keep_deleted;
            if kept.live(event) {
                kept.trim();
            }
        }
    }

    /// Takes the log's settings from Settings; the channels shown follow
    /// them from now on.
    pub(super) fn set_log(&mut self, settings: crate::chat::MessageLogSettings) {
        if !self.log.set_settings(settings) {
            return;
        }
        let enabled = self.log.enabled();
        for channel in self
            .open
            .iter_mut()
            .chain(&mut self.aside)
            .chain(&mut self.recent)
        {
            if enabled {
                channel.keep_deleted = true;
            } else {
                channel.drop_log();
            }
        }
    }

    /// Records a message, an edit or a deletion for the log, before the
    /// channels apply it and let the deleted message go.
    pub(super) fn log_event(&mut self, event: &Live) {
        match event {
            Live::Created(message) => self.log.remember(message),
            Live::Updated(message) => {
                let order = message.order();
                let old = self
                    .open
                    .iter()
                    .chain(&self.aside)
                    .chain(&self.recent)
                    .find(|kept| kept.channel == message.channel_id)
                    .and_then(|kept| kept.message(order))
                    .cloned()
                    .or_else(|| self.log.known(order).cloned());
                if let Some(old) = old {
                    self.log.edited(old, message);
                } else {
                    self.log.remember(message);
                }
            }
            Live::Deleted { channel, id } => {
                let order = id.parse().unwrap_or_default();
                let message = self
                    .open
                    .iter()
                    .chain(&self.aside)
                    .chain(&self.recent)
                    .find(|kept| &kept.channel == channel)
                    .and_then(|kept| kept.message(order))
                    .cloned()
                    .or_else(|| self.log.known(order).cloned());
                if let Some(message) = message {
                    self.log.deleted(channel, message);
                }
            }
            _ => {}
        }
    }

    /// Live events went by without them, so every channel loads its latest
    /// page again when it next opens.
    pub(super) fn missed(&mut self) {
        for channel in self
            .open
            .iter_mut()
            .chain(&mut self.aside)
            .chain(&mut self.recent)
        {
            channel.missed();
        }
    }

    /// Puts the newest messages of the channels that changed on disk.
    pub(super) fn save(&mut self) {
        self.trim_recent();
        let displayed = self
            .open
            .iter()
            .chain(&self.aside)
            .flat_map(|channel| channel.rendered.values())
            .flat_map(|row| &row.attachments)
            .filter_map(|attachment| attachment.preview.as_ref());
        self.previews
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .trim_idle(Instant::now(), displayed);
        for channel in self
            .open
            .iter_mut()
            .chain(&mut self.aside)
            .chain(&mut self.recent)
        {
            save(channel.take_changes());
        }
        self.save_log();
    }

    /// Puts the message log's changed channels on disk, off the async
    /// threads.
    pub(super) fn save_log(&mut self) {
        for (channel, entries) in self.log.take_dirty() {
            tokio::task::spawn_blocking(move || {
                yapfast_discord::cache::save_log(&channel, entries);
            });
        }
    }

    pub(super) fn reopen(&mut self, room: &str) -> Option<OpenChannel> {
        let index = self
            .recent
            .iter()
            .position(|channel| channel.room == room)?;
        Some(self.recent.remove(index))
    }

    pub(super) fn get_mut(&mut self, room: &str) -> Option<&mut OpenChannel> {
        self.open
            .iter_mut()
            .chain(&mut self.aside)
            .chain(&mut self.recent)
            .find(|channel| channel.room == room)
    }

    /// Forgets what the log kept of `order` in `room`, in the channel and on
    /// disk; whether anything went.
    pub(super) fn forget(&mut self, room: &str, order: u64) -> bool {
        let mut channel = None;
        let mut changed = false;
        for kept in self
            .open
            .iter_mut()
            .chain(&mut self.aside)
            .chain(&mut self.recent)
        {
            if kept.room == room {
                channel = Some(kept.channel.clone());
                changed |= kept.forget(order);
            }
        }
        if let Some(channel) = channel {
            changed |= self.log.forget(&channel, order);
        }
        changed
    }

    /// The open channel, or the thread beside it, if it's `room`.
    pub(super) fn shown_mut(&mut self, room: &str) -> Option<&mut OpenChannel> {
        self.open
            .iter_mut()
            .chain(&mut self.aside)
            .find(|channel| channel.room == room)
    }

    /// Whether `room` is on screen: the open channel or the thread beside it.
    pub(super) fn is_open(&self, room: &str) -> bool {
        self.open
            .iter()
            .chain(&self.aside)
            .any(|channel| channel.room == room)
    }
}

/// Writes a channel's messages to disk, off the async threads.
pub(super) fn save(saved: Option<(String, Vec<Message>)>) {
    if let Some((channel, messages)) = saved {
        tokio::task::spawn_blocking(move || {
            yapfast_discord::cache::save_messages(&channel, messages);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(bytes: usize) -> Arc<Picture> {
        Arc::new(Picture {
            rgba: crate::chat::Pixels::new(0, 0, vec![0; bytes]),
            ..Default::default()
        })
    }

    #[test]
    fn dropping_the_cache_keeps_only_the_rows_own_previews() {
        let channels = Channels::default();
        let visible = picture(12);
        let cached = picture(24);
        let weak = Arc::downgrade(&cached);
        let mut cache = channels.previews.lock().unwrap();
        cache.insert("visible".into(), visible.clone());
        cache.insert("cached".into(), cached);
        drop(cache);
        channels.release_previews();
        assert_eq!(channels.previews.lock().unwrap().bytes, 0);
        assert!(weak.upgrade().is_none());
        assert_eq!(Arc::strong_count(&visible), 1);
    }

    #[test]
    fn idle_previews_keep_active_rows_and_the_most_recent_spares() {
        let mut cache = PreviewCache::default();
        let visible = picture(IDLE_SPARES);
        cache.insert("visible".into(), visible.clone());
        for key in ["revisited", "cold", "recent"] {
            cache.insert(key.into(), picture(IDLE_SPARES / 2));
        }
        let handle = cache.get("cold").unwrap();
        drop(cache.get("recent").unwrap());
        let first = cache.last_use.unwrap();
        cache.trim_idle(
            first + PREVIEW_IDLE - Duration::from_secs(1),
            std::iter::once(&visible),
        );
        assert_eq!(cache.pictures.len(), 4);
        drop(cache.get("revisited").unwrap());
        cache.trim_idle(
            cache.last_use.unwrap() + PREVIEW_IDLE,
            std::iter::once(&visible),
        );
        assert!(cache.get("cold").is_none());
        assert_eq!(Arc::strong_count(&handle), 1);
        assert_eq!(cache.bytes, 2 * IDLE_SPARES);
        assert!(cache.get("recent").is_some());
        assert!(cache.get("revisited").is_some());
        assert!(Arc::ptr_eq(&cache.get("visible").unwrap(), &visible));
    }

    #[test]
    fn previews_evict_by_bytes_and_recent_use_without_invalidating_visible_handles() {
        let mut cache = PreviewCache::default();
        let first = picture(PREVIEW_CACHE_BYTES / 2);
        let weak = Arc::downgrade(&first);
        cache.insert("first".into(), first.clone());
        cache.insert("second".into(), picture(PREVIEW_CACHE_BYTES / 2));
        assert!(Arc::ptr_eq(&first, &cache.get("first").unwrap()));
        cache.insert("third".into(), picture(PREVIEW_CACHE_BYTES / 2));
        assert!(
            cache.get("second").is_none(),
            "least recently used leaves first"
        );
        cache.insert("fourth".into(), picture(PREVIEW_CACHE_BYTES / 2));
        assert!(cache.get("first").is_none());
        assert!(
            weak.upgrade().is_some(),
            "a visible row still owns its handle"
        );
        drop(first);
        assert!(
            weak.upgrade().is_none(),
            "eviction releases the cache's ownership"
        );
        assert_eq!(cache.bytes, PREVIEW_CACHE_BYTES);
        cache.insert("third".into(), picture(64));
        assert_eq!(cache.bytes, PREVIEW_CACHE_BYTES / 2 + 64);
        cache.insert("oversized".into(), picture(PREVIEW_CACHE_BYTES + 1));
        assert!(cache.get("oversized").is_none());
        assert_eq!(cache.bytes, PREVIEW_CACHE_BYTES / 2 + 64);
    }
}
