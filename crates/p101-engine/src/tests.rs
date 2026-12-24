mod struct_layouts;

use crate::{
    Engine, ResolveError,
    abi::Node,
    code::{Code, Signature},
    image::{Image, SectionKind},
};
use iced_x86::{Code as Opcode, Decoder, DecoderOptions};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::PathBuf,
};

/// The oldest build that our layouts have to fit, that of 20 Sep. After an update that moves a number
/// of ours they fit only the new one.
const OLDEST_BUILD: u32 = 0x6a97_21e9;

/// Returns the saved images that our layouts have to fit, the oldest first.
fn images_to_fit() -> Vec<Image> {
    let mut images = Image::all_saved();
    images.retain(|image| image.timestamp() >= OLDEST_BUILD);
    images
}

/// Returns what was found in an image, or panics with the build that lacks it.
fn found_in<T>(image: &Image, result: Result<T, ResolveError>) -> T {
    result.unwrap_or_else(|error| panic!("client build {:#x}: {error}", image.timestamp()))
}

/// Lists where the fields, the functions and the signatures are, one in each line. A method has its
/// slot, its function and its vtables: `body.update +0x90 is code at 0x19fcb30 in 0x2d7f480`.
fn listing(image: &Image) -> Vec<String> {
    let code = found_in(image, Code::scan(image, &Engine::signatures()));
    let engine = format!("{:#?}", found_in(image, Engine::find(&code)));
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
    let places = code.signatures.iter();
    let places = places.map(|(signature, rva)| format!("{} at {rva:#x}", signature.name));
    lines.extend(BTreeSet::from_iter(places));
    lines
}

fn listing_path(image: &Image) -> PathBuf {
    let name = format!("src/tests/{:08x}.txt", image.timestamp());
    [env!("CARGO_MANIFEST_DIR"), &name].iter().collect()
}

/// Returns the RVAs and offsets behind a text in a line of a listing, up to the next word.
fn numbers_after(text: &str, line: &str) -> Vec<u32> {
    let numbers = line.split_once(text).map_or("", |(_, numbers)| numbers);
    let words = numbers.split(' ').map_while(|word| word.strip_prefix("0x"));
    words
        .map(|word| u32::from_str_radix(word, 16).unwrap())
        .collect()
}

/// Returns the vtables that a line names.
fn vtables_in(line: &str) -> Vec<u32> {
    [" in ", "vtable at "]
        .map(|text| numbers_after(text, line))
        .concat()
}

/// Returns the function that a line names, and the first one of its first vtable.
fn functions_in(line: &str, image: &Image) -> Vec<u32> {
    let mut functions = numbers_after("code at ", line);
    let vtable = vtables_in(line).first().copied();
    functions.extend(vtable.and_then(|vtable| image.function_at(vtable)));
    functions
}

/// Returns whether each vtable in a line is where the code loads one, and holds the function in its
/// slot and other functions before it.
fn has_vtables(line: &str, image: &Image, loaded_rvas: &HashSet<u32>) -> bool {
    let slot = numbers_after(" +", line)
        .first()
        .copied()
        .unwrap_or_default();
    let function = functions_in(line, image).first().copied();
    vtables_in(line).into_iter().all(|vtable| {
        let mut slots = (vtable..=vtable + slot).step_by(8);
        loaded_rvas.contains(&vtable)
            && slots.all(|slot| image.function_at(slot).is_some())
            && image.function_at(vtable + slot) == function
    })
}

/// Returns the RVAs that a `lea` of the code loads. Each vtable is among them, because the
/// constructors of its class load it.
fn loaded_rvas(image: &Image) -> HashSet<u32> {
    let mut rvas = HashSet::new();
    for (section, code) in image.sections(SectionKind::Code) {
        for (rva, bytes) in (section..).zip(code.array_windows::<7>()) {
            if let [0x48 | 0x4c, 0x8d, operands, distance @ ..] = *bytes
                && operands & 0xc7 == 0x05
            {
                rvas.insert((rva + 7).wrapping_add_signed(i32::from_le_bytes(distance)));
            }
        }
    }
    rvas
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

/// Writes a missing listing and fails, so that somebody compares it.
#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn supported_build_matches_listing() {
    let mut image = Image::supported();
    image.rebase(0);
    let (lines, path) = (listing(&image), listing_path(&image));
    if !path.exists() {
        fs::write(&path, lines.join("\n") + "\n").unwrap();
        panic!("compare the new {} with the old one", path.display());
    }
    let expected = fs::read_to_string(&path).unwrap();
    assert!(
        lines.iter().eq(expected.lines()),
        "{} is out of date; delete it, run the test again and compare",
        path.display()
    );
}

/// An older build must also give what its own listing says, if it has one, but for the places of its
/// signatures.
#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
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
    let newest = images.last().unwrap();
    let expected = listing(newest);
    let mut changes = String::new();
    for image in &images {
        let (build, lines) = (image.timestamp(), listing(image));
        let loaded_rvas = loaded_rvas(image);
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
            if !has_vtables(line, image, &loaded_rvas) {
                report("a vtable that begins elsewhere or has another method in the slot");
            }
        }
        let path = listing_path(image);
        let old_listing = path.exists().then(|| fs::read_to_string(path).unwrap());
        for old in old_listing.iter().flat_map(|listing| listing.lines()) {
            if !old.starts_with("p101_engine::") && !lines.iter().any(|line| line == old) {
                changes += &format!("no longer found in {build:#x}: {old}\n");
            }
        }
    }
    assert!(changes.is_empty(), "{changes}");
}

/// The copies of a node's vtable have to hold all of its methods. And our own walks leave out what the
/// game calls before a walk, because it does nothing.
#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn vtables_are_as_expected() {
    const BEFORE_WALK_SLOT: u32 = 0x18;
    for image in &images_to_fit() {
        let code = found_in(image, Code::scan(image, &Engine::signatures()));
        let engine = found_in(image, Engine::find(&code));
        let node = engine.node.vtable.address().addr() as u32;
        let slots = (node..).step_by(8);
        let methods = slots.take_while(|&slot| image.function_at(slot).is_some());
        assert_eq!(methods.count(), Node::METHOD_COUNT, "methods of a node");

        let update_process = engine.update_process.start_jobs.vtable().addr() as u32;
        let method = image.function_at(update_process + BEFORE_WALK_SLOT);
        let code = image.read(method.unwrap(), 3).unwrap();
        assert_eq!(code, [0xc2, 0, 0], "what the game calls before a walk");
    }
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn rejects_unknown_builds_and_unclear_signatures() {
    let error = Engine::resolve(&Image::all_saved()[0]).unwrap_err();
    assert!(matches!(error, ResolveError::UnknownBuild(_)));

    let signatures = [
        ("missing", "48 8B 48 ?? CC C3 CC C3 CC C3"),
        ("common", "48 89 5C 24 ?? 57 48 83 EC 20"),
    ];
    let signatures = signatures.map(|(name, bytes)| Signature { name, bytes });
    let Err(ResolveError::Signatures(errors)) = Code::scan(&Image::supported(), &signatures) else {
        panic!("the scan accepts unclear signatures");
    };
    let counts = errors.iter().map(|error| (error.name, error.count.min(2)));
    assert!(counts.eq([("missing", 0), ("common", 2)]));
}
