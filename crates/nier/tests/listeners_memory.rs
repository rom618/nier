//! Alone in its program: it counts every byte the program holds.
mod common;
use axum::body::Body;
use axum::http::Request;
use nier::services::listeners::WEBHOOK_BODY_BYTES;
use serde_json::json;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use tower::ServiceExt;

static HELD: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

fn took(bytes: usize) {
    PEAK.fetch_max(HELD.fetch_add(bytes, SeqCst) + bytes, SeqCst);
}

// SAFETY: every call goes to the system's allocator as it is.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        took(layout.size());
        // SAFETY: the caller's promise is passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), SeqCst);
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        took(size);
        HELD.fetch_sub(layout.size(), SeqCst);
        // SAFETY: as above.
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

#[tokio::test]
async fn a_call_of_five_megabytes_without_proof_takes_a_few_times_its_size_at_most() {
    let env = common::env().await;
    let thread = env.new_thread("shop").await;
    let input = json!({"name": "Site", "source": "webhook", "effect": "prompt", "effect_text": "Look.", "with_text": false});
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/listeners"), Some(input)).await;
    assert_eq!(s, 200, "{v}");
    let path = format!("/hook/{}", v["hook_id"].as_str().unwrap());
    let body = format!("[{}{{}}]", r#"{"a":0},"#.repeat((WEBHOOK_BODY_BYTES - 4) / 8));
    assert!(body.len() <= WEBHOOK_BODY_BYTES && body.len() > WEBHOOK_BODY_BYTES - 16);
    let request = Request::builder().method("POST").uri(path).header("content-type", "application/json").body(Body::from(body)).unwrap();
    let app = env.app();

    let before = HELD.load(SeqCst);
    PEAK.store(before, SeqCst);
    let answer = app.oneshot(request).await.unwrap();
    let taken = (PEAK.load(SeqCst) - before) / (1024 * 1024);

    assert_eq!(answer.status().as_u16(), 401);
    println!("a 5 MB call without proof: {taken} MiB at its peak");
    assert!(taken < 40, "a 5 MB call without proof took {taken} MiB");
}
