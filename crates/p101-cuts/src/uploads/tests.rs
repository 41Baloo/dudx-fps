use super::*;
use crate::tests::*;
use p101_engine::abi::UploadItem;
use std::cell::RefCell;

thread_local! {
    static UPLOADED: RefCell<Vec<*mut UploadItem>> = const { RefCell::new(Vec::new()) };
    /// What a loader adds to the meshes during the next upload.
    static ADDED: Cell<*mut UploadItem> = const { Cell::new(null_mut()) };
    static CAN_UPLOAD: Cell<bool> = const { Cell::new(true) };
}

fn lists(renderer: *mut Renderer) -> &'static mut [UploadList; 2] {
    let lists = &engine().renderer.upload_lists;
    unsafe { &mut *lists.address_in(renderer).unwrap() }
}

fn append(list: &mut UploadList, item: *mut UploadItem) {
    unsafe {
        (*item).previous = list.last;
        match list.last.as_mut() {
            Some(last) => last.next = item,
            None => list.first = item,
        }
    }
    list.last = item;
    list.len += 1;
}

/// Checks the links of a list and returns its items.
fn items(list: &UploadList) -> Vec<*mut UploadItem> {
    let (mut items, mut previous, mut next) = (vec![], null_mut(), list.first);
    while let Some(item) = unsafe { next.as_ref() } {
        assert_eq!(item.previous, previous);
        items.push(next);
        previous = next;
        next = item.next;
    }
    assert_eq!((list.last, list.len as usize), (previous, items.len()));
    items
}

/// Uploads everything in the lists, which takes [`Uploads::MIN_TIME_LIMIT`]. If the game cannot
/// upload, only adds null to what is uploaded.
extern "system-unwind" fn upload(renderer: *mut Renderer) -> u8 {
    if !CAN_UPLOAD.get() {
        UPLOADED.with_borrow_mut(|uploaded| uploaded.push(null_mut()));
        return 0;
    }
    let start = Instant::now();
    while start.elapsed() < Uploads::MIN_TIME_LIMIT {}
    for list in lists(renderer) {
        UPLOADED.with_borrow_mut(|uploaded| uploaded.extend(items(list)));
        (list.first, list.last, list.len) = (null_mut(), null_mut(), 0);
    }
    let added = ADDED.take();
    if !added.is_null() {
        append(&mut lists(renderer)[0], added);
    }
    1
}

#[test]
#[ignore = "needs WIZ_DUMP_IMAGES"]
fn spreads_new_items_over_frames() {
    in_own_process(|engine| {
        use windows::Win32::System::Threading::InitializeCriticalSection;
        start(engine);
        install_fake(Upload::site(), upload, &CUT);
        let renderer: *mut Renderer = fake_object(0);
        let lock = engine.renderer.upload_lock.address_in(renderer).unwrap();
        unsafe { InitializeCriticalSection(lock.cast()) };
        let frame = || {
            let result = unsafe { Upload::entry(renderer) };
            assert_eq!(result, u8::from(CAN_UPLOAD.get()));
            UPLOADED.take()
        };
        let [first, second, third, texture, added] = [(); 5].map(|()| fake_object(0));
        for item in [third, first, second] {
            append(&mut lists(renderer)[0], item);
        }
        append(&mut lists(renderer)[1], texture);
        CAN_UPLOAD.set(false);
        assert_eq!(frame(), [null_mut()]);
        assert!(!Uploads::is_finished());
        let left = items(&lists(renderer)[0]);
        assert_eq!(left, [first, second, third], "what fails goes last");
        assert_eq!(unsafe { Upload::entry(null_mut()) }, 0);
        assert_eq!(UPLOADED.take(), [null_mut()]);

        CAN_UPLOAD.set(true);
        ADDED.set(added);
        assert_eq!(frame(), [first, texture]);
        assert!(!Uploads::is_finished());
        assert_eq!(items(&lists(renderer)[0]), [second, third, added]);
        assert_eq!(frame(), [second]);
        UNFINISHED_SINCE.set(Some(Instant::now() - Duration::from_secs(60)));
        assert_eq!(frame(), [third, added]);
        assert!(Uploads::is_finished());

        append(&mut lists(renderer)[0], first);
        ADDED.set(second);
        assert_eq!(frame(), [first]);
        assert!(!Uploads::is_finished());
        assert_eq!(frame(), [second]);
        assert!(Uploads::is_finished());
    });
}
