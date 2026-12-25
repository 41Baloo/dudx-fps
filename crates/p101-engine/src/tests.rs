use crate::{Engine, image::Image};
use iced_x86::{Code as Opcode, Decoder, DecoderOptions};

/// The oldest build that our layouts have to fit, that of 20 Sep. After an update that moves a number
/// of ours they fit only the new one.
const OLDEST_BUILD: u32 = 0x6a97_21e9;

/// Builds of 14.20 and of 14.29 between which only the compiler changed.
const SAME_GAME: [[u32; 2]; 3] = [
    [0x6ad6_4300, 0x6ada_5667],
    [0x6ae1_52b7, 0x6adf_9072],
    [0x6af1_c8a0, 0x6afb_b954],
];

fn images_to_fit() -> Vec<Image> {
    let mut images = Image::all_saved();
    images.retain(|image| image.timestamp() >= OLDEST_BUILD);
    images.sort_by_key(|image| (image.linker_version, image.timestamp()));
    images
}

/// One line for each field and function, such as `body.update +0x90 is code at 0x19fcb30 in 0x2d7f480`.
fn listing(image: &Image) -> Vec<String> {
    let engine = Engine::resolve(image);
    let engine = engine.unwrap_or_else(|error| panic!("build {:#x}: {error}", image.timestamp()));
    let engine = format!("{engine:#?}");
    let mut groups = Vec::new();
    let mut lines = Vec::new();
    for line in engine.lines() {
        let line = line.trim().trim_end_matches(',');
        let (name, value) = line.split_once(": ").unwrap_or(("", line));
        if value.ends_with(['{', '[']) {
            groups.push(name);
        } else if value.ends_with(['}', ']']) {
            groups.pop();
        } else {
            let names = [&groups[..], &[name]].concat().join(".");
            lines.push(format!("{} {value}", names.trim_matches('.')));
        }
    }
    lines
}

/// Returns the RVAs and offsets behind a text in a line of a listing, up to the next word.
fn numbers_after(text: &str, line: &str) -> Vec<u32> {
    let numbers = line.split_once(text).map_or("", |(_, numbers)| numbers);
    let words = numbers.split(' ').map_while(|word| word.strip_prefix("0x"));
    words
        .map(|word| u32::from_str_radix(word, 16).unwrap())
        .collect()
}

/// Returns the function that a line names, and the first one of its first vtable.
fn functions_in(line: &str, image: &Image) -> Vec<u32> {
    let mut functions = numbers_after("code at ", line);
    let vtables = [" in ", "vtable at "].map(|text| numbers_after(text, line));
    let vtable = vtables.iter().flatten().next();
    functions.extend(vtable.and_then(|vtable| image.function_at(*vtable)));
    functions
}

/// Returns the opcodes of a function, which ends where `int3` fills it up to a multiple of 16.
fn opcodes(image: &Image, rva: u32) -> Vec<Opcode> {
    let code = image.read(rva, (image.size() - rva) as usize).unwrap();
    let is_end = |ip: usize| {
        let padding = &code[ip..ip.next_multiple_of(16)];
        !padding.is_empty() && padding.iter().all(|&byte| byte == 0xcc)
    };
    let decoder = Decoder::with_ip(64, code, 0, DecoderOptions::NONE);
    let function = decoder
        .into_iter()
        .take_while(|it| !is_end(it.ip() as usize));
    function.map(|it| it.code()).collect()
}

#[test]
#[ignore = "run by `cargo xtask check-client FOLDER`"]
fn all_builds_have_the_same_engine() {
    /// Functions with other instructions in an older build although they do the same: one has other
    /// registers, and a table of addresses ends the other. A name ends with a space, so that it is
    /// not the start of a longer one.
    const OTHER_CODE: [&str; 2] = ["node.set_child_at ", "renderer.draw_mesh "];
    /// How many of their first instructions are compared all the same.
    const SAME_START: usize = 13;
    let code_in = |line: &str, image: &Image| {
        let functions = functions_in(line, image).into_iter();
        let mut code: Vec<_> = functions.map(|rva| opcodes(image, rva)).collect();
        if OTHER_CODE.iter().any(|name| line.starts_with(name)) {
            code[0].truncate(SAME_START);
        }
        code
    };
    let images = images_to_fit();
    let mut changes = String::new();
    for images in images.chunk_by(|a, b| a.linker_version == b.linker_version) {
        let newest = images.last().unwrap();
        assert!(images.len() > 1, "no other build of this linker");
        let expected = listing(newest);
        for image in images {
            let (build, lines) = (image.timestamp(), listing(image));
            for (line, expected) in lines.iter().zip(&expected) {
                let mut report = |what: &str| {
                    changes +=
                        &format!("{what} in {build:#x}:\n  {line}\n  {expected} in the newest\n");
                };
                if functions_in(line, image).iter().any(|rva| rva % 16 != 0) {
                    report("no function begins there");
                }
                if code_in(line, image) != code_in(expected, newest) {
                    report("other instructions");
                }
            }
        }
    }
    assert!(changes.is_empty(), "{changes}");
}

#[test]
#[ignore = "run by `cargo xtask check-client FOLDER`"]
fn both_compilers_have_the_same_layout() {
    let without_addresses = |line: &str| {
        let words = line.split(' ');
        let words = words.map(|word| if word.starts_with("0x") { "0x" } else { word });
        words.collect::<Vec<_>>().join(" ")
    };
    let images = images_to_fit();
    let find = |build| images.iter().find(|image| image.timestamp() == build);
    for builds in SAME_GAME {
        let [Some(old), Some(new)] = builds.map(find) else {
            continue;
        };
        for (old, new) in listing(old).iter().zip(&listing(new)) {
            assert_eq!(without_addresses(old), without_addresses(new));
        }
    }
}
