use super::*;
use crate::{ai::PROVIDERS, Colors, ContentText};
use slint::{Color, ComponentHandle};

const CHANGED: &str = "选项已更新，请重新选择";

fn color(hex: &str) -> Color {
    let rgb = u32::from_str_radix(&hex[1..], 16).expect("validated theme");
    Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}
impl Updater {
    pub(super) fn poll_content(&mut self, ui: &MainWindow, store: &Store, now: Instant) -> bool {
        let Some(job) = &self.content_job else {
            return false;
        };
        let result = match job.events.try_recv() {
            Ok(Event::Catalog(doc, wire)) => self.accept_content(store, *doc, &wire),
            Err(mpsc::TryRecvError::Empty) => return false,
            _ => Err(anyhow::anyhow!("内容更新失败")),
        };
        self.content_job = None;
        match result {
            Ok(changed) => changed,
            Err(_) => {
                ui.set_content_failed(true);
                self.schedule(ui, now, RETRY);
                false
            }
        }
    }
    // Keep the previous view until the complete validated document has been persisted.
    fn accept_content(&mut self, store: &Store, doc: Catalog, wire: &str) -> Result<bool> {
        if doc.version <= self.content.version {
            return Ok(false);
        }
        ensure!(
            doc.sequence > self.content.sequence
                && doc.features.revision >= self.content.features.revision,
            CHANGED
        );
        let old = store.get::<String>(catalog::CACHE)?;
        let newer = old
            .as_ref()
            .and_then(|v| Catalog::inspect(v.as_bytes()).ok())
            .filter(|d| d.version >= doc.version);
        let next = if let Some(current) = newer {
            current
        } else {
            let expected = old.as_ref().map(serde_json::to_string).transpose()?;
            store.compare_set(
                catalog::CACHE,
                expected.as_deref(),
                &serde_json::to_string(wire)?,
            )?;
            doc
        };
        // A changed menu must never silently map a selection to a different preset.
        if next.features != self.content.features
            || (self
                .selected
                .is_some_and(|i| i >= self.content.features.views.len())
                && next.collections != self.content.collections)
        {
            self.selected = None;
        }
        if next.news != self.content.news {
            self.topic = None;
        }
        self.content = next;
        self.locale = None;
        Ok(true)
    }

    fn accent_labels(&self, ui: &MainWindow) {
        let active = self.content.themes.iter().find(|t| t.id == self.accent);
        let colors = ui.global::<Colors>();
        colors.set_accent_dark(color(active.map_or("#67f1b5", |t| &t.dark)));
        colors.set_accent_light(color(active.map_or("#016f59", |t| &t.light)));
        ui.set_theme_id(active.map_or("", |t| t.id.as_str()).into());
    }
    pub(in crate::desk) fn change_accent(
        &mut self,
        ui: &MainWindow,
        store: &Store,
        id: &str,
    ) -> Result<()> {
        ensure!(
            id.is_empty() || self.content.themes.iter().any(|t| t.id == id),
            CHANGED
        );
        store.set("display-accent", &id)?;
        self.accent = id.into();
        self.accent_labels(ui);
        Ok(())
    }
    fn key(&self, idx: usize) -> SharedString {
        format!("{}-{idx}", self.content.version).into()
    }
    fn index(&self, key: &str) -> Result<usize> {
        let (rev, idx) = key.split_once('-').context(CHANGED)?;
        ensure!(rev == self.content.version.to_string(), CHANGED);
        idx.parse().context(CHANGED)
    }
    pub(in crate::desk) fn choose_chart(&self, key: &str) -> Result<Indicators> {
        Ok(self
            .content
            .charts
            .get(self.index(key)?)
            .context(CHANGED)?
            .settings())
    }
    pub(in crate::desk) fn news_filter(&mut self, ui: &MainWindow, key: &str) -> Result<()> {
        self.topic = if key.is_empty() {
            None
        } else {
            let i = self.index(key)?;
            ensure!(i < self.content.news.len(), CHANGED);
            Some(i)
        };
        ui.set_news_filter(key.into());
        Ok(())
    }
    pub(in crate::desk) fn show_news(&self, a: &crate::news::Article) -> bool {
        self.topic
            .and_then(|i| self.content.news.get(i))
            .is_none_or(|t| t.matches(&a.title, &a.summary))
    }
    fn models(&self, ui: &MainWindow) -> &[String] {
        PROVIDERS
            .get(ui.get_ai_provider() as usize)
            .and_then(|p| self.content.models.get(p.0))
            .map_or(&[], Vec::as_slice)
    }
    pub(in crate::desk) fn model_labels(&self, ui: &MainWindow) {
        ui.set_model_options(model(
            self.models(ui)
                .iter()
                .map(|name| Row {
                    key: name.as_str().into(),
                    name: name.as_str().into(),
                    ..Default::default()
                })
                .collect(),
        ));
    }
    pub(in crate::desk) fn choose_model(&self, ui: &MainWindow, name: &str) -> Result<()> {
        ensure!(
            ui.get_ai_edit() && self.models(ui).iter().any(|m| m == name),
            CHANGED
        );
        ui.set_ai_model(name.into());
        Ok(())
    }
    pub(in crate::desk) fn choose_prompt(&self, ui: &MainWindow, key: &str) -> Result<()> {
        ensure!(ui.get_ai_tab() == 0 && !ui.get_ai_armed(), CHANGED);
        let card = self
            .content
            .prompts
            .get(self.index(key)?)
            .context(CHANGED)?;
        ui.set_ai_prompt(
            card.body[ui.get_language().clamp(0, 3) as usize]
                .as_str()
                .into(),
        );
        Ok(())
    }
    pub(super) fn display_content(&self, ui: &MainWindow) {
        let lang = ui.get_language().clamp(0, 3) as usize;
        let label = |text: &[String; 4]| SharedString::from(text[lang].as_str());
        let c = &self.content;
        ui.set_content_revision(format!("{}  ·  #{}", c.version, c.sequence).into());
        let t = &c.copy;
        ui.set_words(ContentText {
            search: label(&t.search),
            sort: label(&t.sort),
            filters: label(&t.filters),
            chart: label(&t.chart),
            news: label(&t.news),
            empty: label(&t.empty),
            analysis: label(&t.analysis),
            prompt: label(&t.prompt),
            guides: label(&t.guides),
        });
        let row = |i, name| Row {
            key: self.key(i),
            name,
            ..Default::default()
        };
        let cards = |items: &[catalog::Card]| {
            model(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| Row {
                        detail: label(&item.body),
                        ..row(i, label(&item.name))
                    })
                    .collect(),
            )
        };
        ui.set_guides(cards(&c.guides));
        ui.set_analysis_presets(cards(&c.prompts));
        ui.set_chart_presets(model(
            c.charts
                .iter()
                .enumerate()
                .map(|(i, t)| row(i, label(&t.name)))
                .collect(),
        ));
        ui.set_news_topics(model(
            c.news
                .iter()
                .enumerate()
                .map(|(i, t)| row(i, label(&t.name)))
                .collect(),
        ));
        ui.set_news_filter(self.topic.map(|i| self.key(i)).unwrap_or_default());
        ui.set_themes(model(
            c.themes
                .iter()
                .map(|t| Row {
                    key: t.id.as_str().into(),
                    name: label(&t.name),
                    ..Default::default()
                })
                .collect(),
        ));
        self.accent_labels(ui);
        self.model_labels(ui);
    }
}

#[cfg(test)]
pub(super) fn exercise(desk: &mut Desk, ui: &MainWindow, snap: &impl Fn(&str)) {
    use slint::Model;
    let wire = std::str::from_utf8(catalog::BUNDLED).unwrap();
    let idx = desk.updater.content.version.clone();
    let qty = ui.get_quantity();
    let orders = desk.book.sequence;
    let settings = desk.indicators.clone();
    let draft = ui.get_ai_prompt();
    ui.set_ai_prompt("unsaved".into());
    desk.store.set(catalog::CACHE, &"corrupt").unwrap();
    assert_eq!(Catalog::load(&desk.store).version, idx);
    let state = &mut desk.updater;
    state.content.version = semver::Version::new(2, 0, 0);
    state.content.sequence = 8;
    state.content.copy.analysis[0] = "old".into();
    if !state.content.collections.is_empty() {
        state
            .select(ui, state.content.features.views.len() as i32)
            .unwrap();
        state.content.collections[0].symbols.clear();
    }
    assert!(state
        .accept_content(&desk.store, Catalog::bundled(), wire)
        .unwrap());
    state.labels(ui);
    assert!(state.selected.is_none());
    assert!(!state
        .accept_content(&desk.store, Catalog::bundled(), wire)
        .unwrap());
    let mut replay = Catalog::bundled();
    replay.version = semver::Version::new(2, 0, 0);
    assert!(!state
        .accept_content(&desk.store, replay, "invalid")
        .unwrap());
    assert_eq!(
        desk.store.get::<String>(catalog::CACHE).unwrap().unwrap(),
        wire
    );
    assert_eq!(
        ui.get_words().analysis.as_str(),
        state.content.copy.analysis[ui.get_language() as usize]
    );
    assert_eq!(ui.get_ai_prompt(), "unsaved");
    assert_eq!(ui.get_quantity(), qty);
    assert_eq!(desk.indicators, settings);
    assert_eq!(desk.book.sequence, orders);
    ui.set_ai_prompt(draft);
    if let Some(t) = ui.get_themes().row_data(0) {
        desk.action(ui, "accent", &t.key).unwrap();
        assert_eq!(ui.get_theme_id(), t.key);
        assert!(desk.action(ui, "accent", "unknown!").is_err());
        assert_eq!(ui.get_theme_id(), t.key);
        snap("content-theme");
        desk.action(ui, "accent", "").unwrap();
    }
    if let Some(t) = ui.get_news_topics().row_data(0) {
        desk.action(ui, "news-topic", &t.key).unwrap();
        assert_eq!(ui.get_news_filter(), t.key);
        assert!(desk.action(ui, "news-topic", "0-0").is_err());
        desk.action(ui, "news-topic", "").unwrap();
        assert!(ui.get_news_filter().is_empty());
    }
}
