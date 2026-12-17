//! Built-in plugin controls. Share the original settings and their live events.
use super::Pref;
use crate::{
    app::{self, Message},
    controls::{Kind, action},
    form,
    settings::{Card, Event, Key, Page, Section, voice},
};
use iced::Element;

impl<'a> Page<'a> {
    pub(in crate::settings) fn plugins_page(self) -> Element<'a, Message> {
        let look = self.cx.look;
        let prefs = &self.cx.layout.prefs;
        let log = prefs.message_log.unwrap_or(true);
        let hidden = prefs.show_hidden_channels;
        let deafen = prefs.plugin_fake_deafen.unwrap_or(true);
        let soundboard = prefs.plugin_soundboard.unwrap_or(true);
        let overlay = self.cx.layout.voice.voice_overlay;
        let plugins = [
            log,
            hidden,
            deafen,
            soundboard,
            overlay,
            #[cfg(windows)]
            prefs.plugin_remote_control,
        ];
        let count = plugins.iter().filter(|&&on| on).count();
        let summary = form::note(
            look.theme,
            format!("{count} of {} built-in plugins enabled", plugins.len()),
        );
        let open = |label: &'static str, section| {
            action(
                look.theme,
                label,
                Kind::Ghost,
                Some(app::settings(Event::Open(section))),
            )
            .small()
        };
        let chat = if self.linked() && self.lists(Section::Discord) {
            self.card_with(Card::PluginChat, open("Log settings", Section::Discord))
        } else {
            self.card(Card::PluginChat)
        }
        .push(self.flip(Key::PluginLog, log, Pref::MessageLog))
        .push(self.flip(Key::PluginHidden, hidden, Pref::ShowHiddenChannels));
        let calls = self
            .card_with(Card::PluginVoice, open("Voice settings", Section::Voice))
            .push(self.flip(Key::PluginDeafen, deafen, Pref::PluginDeafen))
            .push(self.flip(Key::PluginSoundboard, soundboard, Pref::PluginSoundboard))
            .push(
                self.switch(
                    Key::PluginOverlay,
                    overlay,
                    Some(app::settings(Event::Voice(voice::Event::VoiceOverlay(
                        !overlay,
                    )))),
                )
                .view(look),
            );
        #[cfg(windows)]
        let calls = calls.push(self.flip(
            Key::PluginRemoteControl,
            prefs.plugin_remote_control,
            Pref::PluginRemoteControl,
        ));
        #[cfg(windows)]
        let calls = if prefs.plugin_remote_control {
            use crate::call::assistance::{Control, msg};
            calls.push(
                action(
                    look.theme,
                    "Desktop control (Windows Quick Assist)",
                    Kind::Ghost,
                    Some(msg(Control::Desktop)),
                )
                .small(),
            )
        } else {
            calls
        };
        form::sections(
            std::iter::once(summary)
                .chain(chat.view(look))
                .chain(calls.view(look)),
        )
    }
}
