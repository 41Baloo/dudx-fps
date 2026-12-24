//! The logs of the chat's tabs. Before the game adds a line, all but the team's are shortened to
//! the lines that the chat shows.

#[cfg(test)]
mod tests;

use crate::cut::{Cut, CutError};
use p101_engine::abi::{ChatBox, ChatLine, CppString};
use p101_hooks::{Decision, Game, hook_site};

pub(crate) static CUT: Cut =
    Cut::new("chat").with_hooks(|hooks| hooks.add(|e| &e.chat.show, Show::site()));

hook_site!(Show(chat: *mut ChatBox, line: *mut ChatLine) -> usize, game before ChatLogs::before);

struct ChatLogs;

impl ChatLogs {
    /// UTF-16 units that the game shows of a log at most, in whole lines from its end.
    const MAX_SHOWN: usize = 0x4000;

    fn before(game: Game<'_>, chat: *mut ChatBox, _: *mut ChatLine) -> Decision<(), usize> {
        CUT.run(|| Self::shorten_all(game, chat));
        Decision::Forward(())
    }

    fn shorten_all(game: Game<'_>, chat: *mut ChatBox) -> Result<(), CutError> {
        const MAX_CHANNELS: usize = 16;
        let layout = &game.engine().chat;
        let channels = game.read_field(&layout.channel_logs, chat)?;
        let bytes = channels.end.addr().wrapping_sub(channels.begin.addr());
        let count = bytes / size_of::<CppString<u16>>();
        if count > MAX_CHANNELS {
            return Err(CutError::TooManyChannels);
        }
        let logs = layout.logs.iter().filter_map(|log| log.address_in(chat));
        let channel_logs = (0..count).map(|channel| channels.begin.wrapping_add(channel));
        logs.chain(channel_logs)
            .try_for_each(|log| Self::shorten(game, log))
    }

    /// Shortens a log to its newest whole lines that fit into [`Self::MAX_SHOWN`], or leaves it as
    /// it is if none fits. Also reads the terminator, and the unit before those that fit, which may
    /// be the line break before the first whole line.
    fn shorten(game: Game<'_>, log: *mut CppString<u16>) -> Result<(), CutError> {
        let text = game.read(log)?;
        if text.length <= Self::MAX_SHOWN {
            return Ok(());
        }
        if text.length > text.capacity {
            return Err(CutError::InvalidLength);
        }
        let start = text.length - Self::MAX_SHOWN - 1;
        let from = text.characters.wrapping_add(start);
        let mut tail = Vec::new();
        game.read_to_vec(from, Self::MAX_SHOWN + 2, &mut tail)?;
        if tail.last() != Some(&0) {
            return Err(CutError::Unterminated);
        }
        let is_line_break = |unit: &u16| *unit == u16::from(b'\n');
        if let Some(terminated_lines) = tail.splitn(2, is_line_break).nth(1)
            && terminated_lines != [0]
        {
            unsafe {
                game.write(text.characters, terminated_lines)?;
                game.write(&raw mut (*log).length, &[terminated_lines.len() - 1])?;
            }
        }
        Ok(())
    }
}
