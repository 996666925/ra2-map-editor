//! One outstanding decode for the visible rows. The full preview keeps its own
//! worker, so browsing cannot replace a selection, frame or picture session.
use super::*;
use std::collections::BTreeMap;

// Indices refer to either the winning catalog or a particular MIX's member
// list (including nested archives). Filters only change which indices we see.
type Key = (Option<Arc<str>>, usize);
type Tile = (u64, Option<egui::TextureHandle>);
const CAPACITY: usize = 192;

#[derive(Default)]
pub(super) struct Thumbnails {
    service: Option<PreviewService>,
    pending: Option<(u64, Key)>,
    cache: BTreeMap<Key, Tile>,
    palette: String,
    color_key: bool,
    clock: u64,
}

pub(super) fn supported(kind: AssetKind) -> bool {
    matches!(
        kind,
        AssetKind::Tmp
            | AssetKind::Shp
            | AssetKind::Palette
            | AssetKind::Pcx
            | AssetKind::Picture
            | AssetKind::Vxl
    )
}

impl Thumbnails {
    pub(super) fn suspend(&mut self) {
        self.service = None;
        self.pending = None;
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let (Some(worker), Some((id, _))) = (&self.service, &self.pending) else {
            return;
        };
        let texture = match worker.try_recv() {
            Ok(None) => return,
            Ok(Some(response)) if response.id == *id => match response.result {
                Ok(PreviewOutput::Thumbnail(image)) => Some(ctx.load_texture(
                    "resource-thumbnail",
                    image,
                    egui::TextureOptions::NEAREST,
                )),
                _ => None,
            },
            _ => None,
        };
        let (_, key) = self.pending.take().unwrap();
        self.insert(key, texture);
    }

    fn insert(&mut self, key: Key, texture: Option<egui::TextureHandle>) {
        // Cache failures too, so one bad asset can't stall the rest of the grid.
        if self.cache.len() >= CAPACITY
            && let Some(oldest) = self
                .cache
                .iter()
                .min_by_key(|(_, (time, _))| *time)
                .map(|(key, _)| key.clone())
        {
            self.cache.remove(&oldest);
        }
        self.cache.insert(key, (self.clock, texture));
    }

    pub(super) fn get(
        &self,
        archive: Option<&Arc<str>>,
        index: usize,
    ) -> Option<&Option<egui::TextureHandle>> {
        self.cache
            .get(&(archive.cloned(), index))
            .map(|(_, texture)| texture)
    }

    #[cfg(test)]
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
}

impl Browser {
    pub(super) fn load_thumbnails(&mut self, ctx: &egui::Context, visible: std::ops::Range<usize>) {
        let Some(catalog) = &self.catalog else { return };
        let Some(source) = &self.source else { return };
        let entries = self.filters.entries(catalog);
        let archive = self.filters.archive();
        let thumbs = &mut self.thumbnails;
        if thumbs.palette != self.preferences.palette
            || thumbs.color_key != self.options.pcx_color_key
        {
            thumbs.palette.clone_from(&self.preferences.palette);
            thumbs.color_key = self.options.pcx_color_key;
            thumbs.cache.clear();
            thumbs.pending = None;
        }
        thumbs.clock += 1;
        thumbs.poll(ctx);
        let mut first_missing = None;
        let mut still_visible = false;
        // Even an unusually tall viewport must never evict and request its
        // own first row on every repaint.
        for &index in self.filtered[visible]
            .iter()
            .filter(|&&i| supported(entries[i].kind))
            .take(CAPACITY)
        {
            let key = (archive.cloned(), index);
            if let Some((time, _)) = thumbs.cache.get_mut(&key) {
                *time = thumbs.clock;
            } else if thumbs
                .pending
                .as_ref()
                .is_some_and(|(_, pending)| *pending == key)
            {
                still_visible = true;
            } else {
                first_missing.get_or_insert(key);
            }
        }
        if still_visible {
            return;
        }
        let Some(key) = first_missing else {
            if thumbs.pending.is_some() {
                thumbs.suspend();
            }
            return;
        };
        let entry = &entries[key.1];
        let member = self.filters.member(entry);
        let palette = self.file_palette(
            entry.kind,
            &entry.name,
            member.as_ref().map(|(archive, _)| archive),
        );
        let request = PreviewRequest {
            source: source.clone(),
            mix: preview::MixRequest {
                file: self.mix.file.clone(),
                member,
            },
            refresh: false,
            action: PreviewAction::Thumbnail(PreviewSelection {
                kind: entry.kind,
                name: entry.name.clone(),
                index: 0,
                palette,
                options: PreviewOptions {
                    pcx_color_key: self.options.pcx_color_key,
                    ..Default::default()
                },
            }),
        };
        let thumbs = &mut self.thumbnails;
        if thumbs.service.is_none() {
            thumbs.service = preview_service(ctx.clone()).ok();
        }
        // Submitting a new row automatically cancels an offscreen request.
        let id = thumbs
            .service
            .as_ref()
            .and_then(|worker| worker.request(request).ok());
        if let Some(id) = id {
            thumbs.pending = Some((id, key));
        } else {
            thumbs.suspend();
            thumbs.insert(key, None);
            ctx.request_repaint();
        }
    }
}
