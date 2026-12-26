#[path = "../src/library/providers/byok.rs"]
mod byok;
#[path = "../src/library/providers/freesound.rs"]
mod freesound;
#[path = "../src/library/providers/pexels.rs"]
mod pexels;
#[path = "../src/library/providers/pixabay.rs"]
mod pixabay;
use serde_json::json;
#[test]
fn pexels_files() {
    let photo=pexels::parse(&json!({"id":1,"src":{"original":"https://images.pexels.com/a.jpeg?x=2"},"photographer":"A"}),true).unwrap();
    assert_eq!(photo.extension("pexels").unwrap(), "jpeg");
    assert_eq!(photo.author.unwrap(), "A");
    let mut file=pexels::parse(&json!({"id":2,"video_files":[{"file_type":"video/mp4","link":"https://videos.pexels.com/a.mp4"}]}),false).unwrap();
    assert_eq!(file.extension("pexels").unwrap(), "mp4");
    for bad in [
        "http://videos.pexels.com/x.mp4",
        "https://videos.pexels.com.evil.net/x.mp4",
        "https://videos.pexels.com@localhost/a.mp4",
        "https://127.0.0.1/a.mp4",
        "https://videos.pexels.com/x.exe",
        "https://videos.pexels.com:8888/a.mp4",
        "https://videos.pexels.com/a\nurl=test.mp4",
    ] {
        file.url = bad.into();
        assert!(file.extension("pexels").is_none());
    }
}
#[test]
fn pixabay_video_and_sound() {
    let item = json!({"id":42,"tags":"dog, barking","audioURL":"https://cdn.pixabay.com/a.mp3","videos":{"medium":{"url":"https://cdn.pixabay.com/a.mp4"}}});
    for (audio, ext) in [(true, "mp3"), (false, "mp4")] {
        let entry = pixabay::parse(&item, audio).unwrap();
        assert_eq!(entry.extension("pixabay").unwrap(), ext);
        assert_eq!(entry.tags.len(), 2);
    }
    assert!(byok::valid_mp4(b"\0\0\0\x10ftypisom0000"));
    assert!(!byok::valid_mp4(b"<html>not a video</html>"));
}
#[test]
fn freesound_preview_licenses() {
    let mut item = json!({"id":5,"username":"a","name":"Rain","previews":{"preview-hq-ogg":"https://cdn.freesound.org/a.ogg"}});
    for (path, license) in [
        ("publicdomain/zero/1.0", "CC0-1.0"),
        ("licenses/by/4.0", "CC-BY-4.0"),
        ("licenses/by-nc/3.0", "CC-BY-NC-3.0"),
    ] {
        item["license"] = json!(format!("https://creativecommons.org/{path}/"));
        let a = freesound::parse(&item).unwrap();
        assert_eq!(a.license, license);
        assert_eq!(a.extension("freesound").unwrap(), "ogg");
    }
    item["license"] = json!("untrusted");
    assert!(freesound::parse(&item).is_none());
}
