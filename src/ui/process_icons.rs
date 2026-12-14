//! Loads process icons away from the UI thread, with a bounded work queue.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    thread,
};

use crate::platform::{ICON_SIZE, process_icon};
use eframe::egui::{self, TextureHandle};

type Key = (u32, String);
type Loaded = (Key, Option<Vec<u8>>);

enum Icon {
    Pending,
    Missing,
    Ready(TextureHandle),
}
struct Cache {
    entries: HashMap<Key, Icon>,
    requests: mpsc::SyncSender<Key>,
    results: mpsc::Receiver<Loaded>,
}

impl Cache {
    fn new() -> Self {
        let (requests, jobs) = mpsc::sync_channel::<Key>(128);
        let (results, completed) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(key) = jobs.recv() {
                let pixels = process_icon(key.0);
                if results.send((key, pixels)).is_err() {
                    break;
                }
            }
        });
        Self {
            entries: HashMap::new(),
            requests,
            results: completed,
        }
    }

    fn get(&mut self, ctx: &egui::Context, key: Key) -> Option<TextureHandle> {
        while let Ok((key, pixels)) = self.results.try_recv() {
            if matches!(self.entries.get(&key), Some(Icon::Pending)) {
                let icon = pixels
                    .map(|pixels| {
                        let image = egui::ColorImage::from_rgba_unmultiplied(
                            [ICON_SIZE, ICON_SIZE],
                            &pixels,
                        );
                        Icon::Ready(ctx.load_texture(
                            format!("process-icon-{}-{}", key.0, key.1),
                            image,
                            Default::default(),
                        ))
                    })
                    .unwrap_or(Icon::Missing);
                self.entries.insert(key, icon);
            }
        }
        if !self.entries.contains_key(&key) {
            if self.entries.len() >= 1024 {
                self.entries.clear();
            }
            if self.requests.try_send(key.clone()).is_ok() {
                self.entries.insert(key.clone(), Icon::Pending);
            }
        }
        match self.entries.get(&key) {
            Some(Icon::Ready(texture)) => Some(texture.clone()),
            _ => None,
        }
    }
}

pub fn icon(ctx: &egui::Context, pid: u32, name: &str) -> Option<TextureHandle> {
    let id = egui::Id::new("process_icon_cache");
    let cache = ctx.data_mut(|data| {
        if let Some(cache) = data.get_temp::<Arc<Mutex<Cache>>>(id) {
            cache
        } else {
            let cache = Arc::new(Mutex::new(Cache::new()));
            data.insert_temp(id, cache.clone());
            cache
        }
    });
    cache
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(ctx, (pid, name.to_owned()))
}
