//! Prints signed stream URLs for the song ids given, with the dev build's saved login
//! (`tools/audio/verify.py` fetches songs with them); `--url CALL` signs any API call
//! (e.g. `--url "search3?query=&songCount=500"`).
use zotify_core::data::{api, session_store::SessionStore, urls};
fn main() {
    zrt::rt::init(|| {});
    let session = SessionStore::new("");
    let cr = session.current_credentials().expect("signed in");
    let ids: Vec<String> = std::env::args().skip(1).collect();
    if ids.first().is_some_and(|a| a == "--url") {
        println!("{}", api::sign(&format!("{}{}", urls::BASE, ids[1]), &cr).unwrap());
        return;
    }
    for id in ids {
        println!("{id}\t{}", api::sign(&urls::stream(&id), &cr).unwrap());
    }
}
