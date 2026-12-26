use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::AnyThread;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardItem, NSPasteboardTypeHTML, NSPasteboardTypeString,
    NSPasteboardWriting,
};
use objc2_foundation::{NSArray, NSData, NSDistributedLock, NSString};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct SavedItem {
    entries: Vec<(String, Vec<u8>)>,
}

struct ActiveClipboardTransaction {
    saved_items: Vec<SavedItem>,
    temporary_change_count: isize,
    lock: Retained<NSDistributedLock>,
}

// `NSDistributedLock` is `Send + Sync` in `objc2-foundation`.
static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);
static TRANSACTIONS: LazyLock<Mutex<HashMap<u64, ActiveClipboardTransaction>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn acquire_distributed_lock() -> Result<Retained<NSDistributedLock>, String> {
    let lock_path = std::env::temp_dir().join("ego-browser-clipboard.lock");
    let ns_path = NSString::from_str(&lock_path.to_string_lossy());
    let lock = NSDistributedLock::initWithPath(NSDistributedLock::alloc(), &ns_path)
        .ok_or_else(|| "could not allocate NSDistributedLock".to_string())?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while !lock.tryLock() {
        let lock_date = lock.lockDate();
        let lock_ts = lock_date.timeIntervalSince1970();
        let now_ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        if lock_ts > 0.0 && (now_ts - lock_ts) > 30.0 {
            lock.breakLock();
            continue;
        }
        if Instant::now() >= deadline {
            return Err("another ego-browser process is using the clipboard".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(lock)
}

fn snapshot_pasteboard(pasteboard: &NSPasteboard) -> Vec<SavedItem> {
    let Some(items) = pasteboard.pasteboardItems() else {
        return Vec::new();
    };
    let mut saved = Vec::with_capacity(items.count());
    for item in items.iter() {
        let types = item.types();
        let mut entries = Vec::with_capacity(types.count());
        for pb_type in types.iter() {
            if let Some(data) = item.dataForType(&pb_type) {
                let bytes = unsafe { data.as_bytes_unchecked().to_vec() };
                entries.push((pb_type.to_string(), bytes));
            }
        }
        saved.push(SavedItem { entries });
    }
    saved
}

fn restore_pasteboard(pasteboard: &NSPasteboard, saved_items: &[SavedItem]) -> Result<(), String> {
    pasteboard.clearContents();
    if saved_items.is_empty() {
        return Ok(());
    }
    let mut writers: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> =
        Vec::with_capacity(saved_items.len());
    for saved in saved_items {
        let item = NSPasteboardItem::init(NSPasteboardItem::alloc());
        for (pb_type_str, bytes) in &saved.entries {
            let pb_type = NSString::from_str(pb_type_str);
            let ns_data = NSData::with_bytes(bytes);
            item.setData_forType(&ns_data, &pb_type);
        }
        writers.push(ProtocolObject::from_retained(item));
    }
    let array = NSArray::from_retained_slice(&writers);
    if !pasteboard.writeObjects(&array) {
        return Err("NSPasteboard rejected the saved clipboard items".into());
    }
    Ok(())
}

pub fn begin_darwin_clipboard(text: &str, html: Option<&str>) -> Result<u64, String> {
    let lock = acquire_distributed_lock()?;
    let pasteboard = NSPasteboard::generalPasteboard();
    let saved_items = snapshot_pasteboard(&pasteboard);

    let set_result = (|| -> Result<(), String> {
        pasteboard.clearContents();
        let ns_text = NSString::from_str(text);
        if unsafe { !pasteboard.setString_forType(&ns_text, NSPasteboardTypeString) } {
            return Err("NSPasteboard rejected the temporary text".into());
        }
        if let Some(html_str) = html {
            let ns_html = NSString::from_str(html_str);
            if unsafe { !pasteboard.setString_forType(&ns_html, NSPasteboardTypeHTML) } {
                return Err("NSPasteboard rejected the temporary HTML".into());
            }
        }
        Ok(())
    })();

    if let Err(err) = set_result {
        let _ = restore_pasteboard(&pasteboard, &saved_items);
        lock.unlock();
        return Err(err);
    }

    let temporary_change_count = pasteboard.changeCount();
    let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    TRANSACTIONS.lock().insert(
        handle,
        ActiveClipboardTransaction {
            saved_items,
            temporary_change_count,
            lock,
        },
    );
    Ok(handle)
}

pub fn finish_darwin_clipboard(handle: u64) -> Result<&'static str, String> {
    let tx = TRANSACTIONS
        .lock()
        .remove(&handle)
        .ok_or_else(|| "clipboard transaction handle not found".to_string())?;

    let pasteboard = NSPasteboard::generalPasteboard();
    let result = if pasteboard.changeCount() != tx.temporary_change_count {
        Ok("changed")
    } else {
        restore_pasteboard(&pasteboard, &tx.saved_items).map(|()| "restored")
    };
    tx.lock.unlock();
    result
}
