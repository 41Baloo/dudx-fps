use super::*;
use crate::tests::*;
use p101_engine::abi::Vector;
use std::{ptr::null_mut, slice};

const LIMIT: usize = ChatLogs::MAX_SHOWN;

fn read(text: &CppString<u16>) -> String {
    let units = unsafe { slice::from_raw_parts(text.characters, text.length + 1) };
    assert_eq!(units.last(), Some(&0));
    String::from_utf16(&units[..text.length]).unwrap()
}

#[test]
fn long_text_keeps_visible_lines() {
    let line = |length: usize| "x".repeat(length);
    let cases = [
        (format!("a\n{}", line(LIMIT - 2)), LIMIT),
        (format!("{}\n", line(LIMIT)), LIMIT + 1),
        (format!("a\n{}", line(LIMIT + 1)), LIMIT + 3),
        (format!("a\n{}", line(LIMIT)), LIMIT),
        (format!("{}\nb\nc", line(LIMIT)), 3),
    ];
    for (before, kept) in cases {
        let mut text = cpp_string(before.encode_utf16());
        on_game_thread(|game| ChatLogs::shorten(game, &mut text)).unwrap();
        assert_eq!(read(&text), before[before.len() - kept..]);
    }
}

extern "system-unwind" fn show(_: *mut ChatBox, _: *mut ChatLine) -> usize {
    0
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn new_line_shortens_all_but_team_log() {
    const TEAM: usize = 4;
    in_own_process(|engine| {
        let layout = &start(engine).get().chat;
        install_fake(Show::site(), show, &CUT);
        let [long, shortened] = [4000, LIMIT / 7].map(|count| "a line\n".repeat(count));
        let chat = fake_object(0);
        let first = layout.logs[0].address_in(chat).unwrap();
        let logs = unsafe { slice::from_raw_parts_mut(first, 5) };
        logs.fill_with(|| cpp_string(long.encode_utf16()));
        let mut channels = [(); 4].map(|()| cpp_string(long.encode_utf16()));
        let range = channels.as_mut_ptr_range();
        let list = Vector {
            begin: range.start,
            end: range.end,
            capacity_end: range.end,
        };
        layout.channel_logs.set(chat, list);
        unsafe { Show::entry(chat, null_mut()) };
        for (tab, log) in logs.iter().enumerate() {
            assert_eq!(read(log), if tab == TEAM { &*long } else { &*shortened });
        }
        assert!(channels.iter().all(|log| read(log) == shortened));
    });
}
