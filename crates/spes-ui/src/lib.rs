mod animation;
mod cursor;
mod date;
mod dependencies;
mod events;
mod image_animation;
mod input;
mod layout_animation;
mod lists;
mod menu;
mod pointer;
mod popover;
mod range;
mod resources;
mod rich;
mod routing;
mod scroll;
mod search;
mod select;
mod selection;
mod semantics;
mod spell;
mod tables;
mod temporal;
mod text_selection;
mod timer;
mod tooltip;
mod trees;
mod view_transition;

pub use cursor::{CursorImage, CursorRequest};
pub use input::{
    GestureEvent, GestureInput, GestureKind, GesturePhase, ImeEvent, Key, KeyInput, KeyState,
    Modifiers, NamedKey, PointerEvent, PointerId, PointerKind, PointerPhase, ScrollInput,
    ScrollPhase, ScrollSource, UiEvent,
};
pub use resources::UiResources;
pub use rich::RichCommand;
pub use semantics::{
    ReorderDirection, ReorderOptions, RichNavigation, SemanticAction, SemanticId, Semantics,
    SemanticsNode, SemanticsTextRun, SemanticsTextSelection,
};
pub use spell::SpellRequest;
pub use spes_document::PopupKind;
pub use spes_input::KeyChord;
pub use spes_text::{SearchQuery, TextSearchMatch};

use animation::{KeyframeAnimation, LayoutAnimation, MotionClock, NodeAnimation, VisualAnimation};
use dependencies::DependencyIndex;
use lists::ListView;
use pointer::{PointerState, TouchGesture};
use scroll::ScrollState;
use spes_data::{Path, RichText, RichTextSpan, Store, Template, Value, resolve_path};
use spes_document::{
    AnimationTimeline, ColorScheme, CursorStyle, Display, Document, DocumentChange, InheritedView,
    NodeId, Overflow, PointerEvents, QuerySnapAxis, ResolvedNode, Role, ScrollEdge,
    ScrollSnapAlign, ScrollSnapAxis, ScrollSnapStrictness, SnapAlign, StateFlags, TimelineAxis,
    Transition, Visibility, VisualStyle, WindowAction,
};
use spes_geometry::{Corners, Edges, Point, Rect, Size};
use spes_image::{ImageSource, ImageStore};
use spes_layout::{LayoutEngine, text_format, text_format_with_patch};
use spes_locale::{Locale, Localizer};
use spes_paint::{PaintInput, Scene, ScenePainter};
use spes_text::{RichTextEditor, TextEditor};
use spes_transfer::{DropEffect, TransferData, TransferImage};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use timer::TimerState;
use unicode_segmentation::UnicodeSegmentation;

struct ChangeOutcome {
    layout_changed: bool,
    scene_changed: bool,
}

#[derive(Clone, Copy, Debug)]
struct DiscreteTarget {
    visible: bool,
    display: Display,
    visibility: Visibility,
}

fn transition_animatable(transition: Transition) -> bool {
    match transition {
        Transition::Instant => false,
        Transition::Tween { duration_ms, .. } => duration_ms > 0.0,
        Transition::Spring { .. } => true,
    }
}

fn apply_visual_to_resolved(
    resolved: &mut ResolvedNode,
    parent_effective_zoom: f32,
    visual: &VisualStyle,
) -> f32 {
    let effective_zoom = parent_effective_zoom * visual.zoom;
    assert!(
        effective_zoom.is_finite() && effective_zoom > 0.0,
        "an animated zoom resolves to a positive finite factor"
    );
    let ratio = effective_zoom / resolved.effective_zoom;
    if (ratio - 1.0).abs() > f32::EPSILON {
        resolved.style.scale_zoom(ratio);
        for span in &mut resolved.spans {
            span.style.scale_zoom(ratio);
        }
    }
    resolved.effective_zoom = effective_zoom;
    visual.apply(&mut resolved.style);
    ratio
}

fn resolved_rendered(resolved: &ResolvedNode) -> bool {
    resolved.is_rendered()
}

#[derive(Clone, Copy, Debug)]
struct ClickRecord {
    node: NodeId,
    position: Point,
    time: Instant,
    count: u8,
}

pub struct Ui {
    document: Document,
    store: Store,
    history_pointers: HashSet<PointerId>,
    edit_session: Option<NodeId>,
    edit_session_serial: u64,
    resolved: HashMap<NodeId, ResolvedNode>,
    inherited_views: HashMap<NodeId, Option<InheritedView>>,
    query_states: HashMap<NodeId, Vec<String>>,
    dependencies: DependencyIndex,
    editable_nodes: HashSet<NodeId>,
    scroll_nodes: HashSet<NodeId>,
    list_nodes: HashSet<NodeId>,
    pending_editable: HashSet<NodeId>,
    pending_scrolls: HashSet<NodeId>,
    dirty_lists: HashSet<NodeId>,
    layout: LayoutEngine,
    resources: Arc<Mutex<UiResources>>,
    scene: Scene,
    scene_painter: ScenePainter,
    viewport: Size,
    scale: f32,
    built_viewport: Size,
    built_scale: f32,
    image_revision: u64,
    font_revision: u64,
    atlas_placement: u64,
    image_placement: u64,
    generation: u64,
    pointers: HashMap<PointerId, PointerState>,
    captures: HashMap<PointerId, NodeId>,
    touch_gesture: Option<TouchGesture>,
    key_pressed: Option<NodeId>,
    focused: Option<NodeId>,
    last_editable: Option<NodeId>,
    focus_visible: bool,
    focus_ring_dirty: bool,
    roving_focus: HashMap<NodeId, NodeId>,
    autofocus_consumed: HashSet<NodeId>,
    active_modal: Option<NodeId>,
    modal_focus: Vec<(NodeId, Option<NodeId>)>,
    animations: HashMap<NodeId, NodeAnimation>,
    discrete_pending: HashMap<NodeId, DiscreteTarget>,
    layout_animations: HashMap<NodeId, LayoutAnimation>,
    zoom_layout_skip: HashSet<NodeId>,
    pending_view_transition: Option<view_transition::PendingViewTransition>,
    view_transition: Option<view_transition::ViewTransition>,
    clock: MotionClock,
    paused: bool,
    reduce_motion: bool,
    relocalize: bool,
    editors: HashMap<NodeId, TextEditor>,
    rich_editors: HashMap<NodeId, RichTextEditor>,
    scrolls: HashMap<NodeId, ScrollState>,
    lists: HashMap<NodeId, ListView>,
    tables: HashMap<NodeId, tables::TableView>,
    table_states: HashMap<NodeId, tables::TableState>,
    table_nodes: HashMap<NodeId, tables::TableNodeKind>,
    table_edit: Option<tables::TableEdit>,
    table_drag: Option<tables::TableDrag>,
    trees: HashMap<NodeId, trees::TreeView>,
    tree_states: HashMap<NodeId, trees::TreeState>,
    tree_nodes: HashMap<NodeId, trees::TreeNodeMeta>,
    editor_scroll_limits: HashMap<NodeId, f32>,
    events: Vec<UiEvent>,
    ime_preedit: Option<(String, Option<(usize, usize)>)>,
    debug_overlay: Option<NodeId>,
    color_scheme: ColorScheme,
    high_contrast: bool,
    drag_target: Option<NodeId>,
    diagnostic_markers: bool,
    menu_overlay: Option<menu::MenuOverlay>,
    select_overlay: Option<select::SelectOverlay>,
    date_overlay: Option<date::DateOverlay>,
    temporal_edit: Option<temporal::TemporalEdit>,
    image_playback: HashMap<String, image_animation::ImagePlayback>,
    image_paused: HashSet<String>,
    client_menu_bar_enabled: bool,
    menu_bar: Option<menu::ClientMenuBar>,
    menu_scroll_restore: Vec<(NodeId, Point)>,
    tooltip: Option<tooltip::TooltipState>,
    tooltip_dismissed: Option<NodeId>,
    popover_focus: Vec<(NodeId, Option<NodeId>)>,
    reorder: Option<lists::ReorderDrag>,
    selection_handles: Option<text_selection::SelectionHandles>,
    touch_selection: Option<NodeId>,
    touch_selection_hold: Option<text_selection::TouchSelectionHold>,
    last_click: Option<ClickRecord>,
    pending_callbacks: Vec<events::PendingCallback>,
    reported_focus: Option<NodeId>,
    reported_hover: Option<NodeId>,
    reported_scrolls: HashMap<NodeId, Point>,
    spell_entries: HashMap<NodeId, spell::SpellEntry>,
    spell_issues: HashMap<NodeId, Vec<spes_text::SpellingIssue>>,
    spell_requests: Vec<SpellRequest>,
    spell_revision: u64,
    spell_dirty: bool,
    searches: HashMap<NodeId, search::SearchSession>,
    active_search: Option<NodeId>,
    timers: BTreeMap<String, TimerState>,
}

impl Ui {
    pub fn new(document: Document, data: Value, viewport: Size) -> Self {
        Self::new_with_resources(UiResources::shared(), document, data, viewport)
    }

    pub fn new_with_resources(
        resources: Arc<Mutex<UiResources>>,
        document: Document,
        data: Value,
        viewport: Size,
    ) -> Self {
        assert!(
            viewport.width > 0.0 && viewport.height > 0.0,
            "the viewport has a non-zero area"
        );
        let mut data = data;
        if !document.theme().is_empty() {
            let Value::Table(table) = &mut data else {
                panic!("a themed document data root is a table");
            };
            table.insert(
                "theme".to_string(),
                document.theme().resolve_with(ColorScheme::Light, false),
            );
        }
        let localizer = Rc::new(Localizer::new(
            document.catalog(),
            document.catalog().default_locale().clone(),
        ));
        let mut store = Store::new(data);
        store.set_localizer(localizer);
        store.set_computed(document.computed().to_vec());
        let timers = timer::initial_states(&document, &store);
        let mut ui = Self {
            document,
            store,
            history_pointers: HashSet::new(),
            edit_session: None,
            edit_session_serial: 0,
            resolved: HashMap::new(),
            inherited_views: HashMap::new(),
            query_states: HashMap::new(),
            dependencies: DependencyIndex::default(),
            editable_nodes: HashSet::new(),
            scroll_nodes: HashSet::new(),
            list_nodes: HashSet::new(),
            pending_editable: HashSet::new(),
            pending_scrolls: HashSet::new(),
            dirty_lists: HashSet::new(),
            layout: LayoutEngine::new(),
            resources,
            scene: Scene::new(),
            scene_painter: ScenePainter::new(),
            viewport,
            scale: 1.0,
            built_viewport: Size::ZERO,
            built_scale: 0.0,
            image_revision: 0,
            font_revision: 0,
            atlas_placement: 0,
            image_placement: 0,
            generation: 0,
            pointers: HashMap::new(),
            captures: HashMap::new(),
            touch_gesture: None,
            key_pressed: None,
            focused: None,
            last_editable: None,
            focus_visible: false,
            focus_ring_dirty: false,
            roving_focus: HashMap::new(),
            autofocus_consumed: HashSet::new(),
            active_modal: None,
            modal_focus: Vec::new(),
            animations: HashMap::new(),
            discrete_pending: HashMap::new(),
            layout_animations: HashMap::new(),
            zoom_layout_skip: HashSet::new(),
            pending_view_transition: None,
            view_transition: None,
            clock: MotionClock::default(),
            paused: false,
            reduce_motion: false,
            relocalize: false,
            editors: HashMap::new(),
            rich_editors: HashMap::new(),
            scrolls: HashMap::new(),
            lists: HashMap::new(),
            tables: HashMap::new(),
            table_states: HashMap::new(),
            table_nodes: HashMap::new(),
            table_edit: None,
            table_drag: None,
            trees: HashMap::new(),
            tree_states: HashMap::new(),
            tree_nodes: HashMap::new(),
            editor_scroll_limits: HashMap::new(),
            events: Vec::new(),
            ime_preedit: None,
            debug_overlay: None,
            color_scheme: ColorScheme::Light,
            high_contrast: false,
            drag_target: None,
            diagnostic_markers: false,
            menu_overlay: None,
            select_overlay: None,
            date_overlay: None,
            temporal_edit: None,
            image_playback: HashMap::new(),
            image_paused: HashSet::new(),
            client_menu_bar_enabled: false,
            menu_bar: None,
            menu_scroll_restore: Vec::new(),
            tooltip: None,
            tooltip_dismissed: None,
            popover_focus: Vec::new(),
            reorder: None,
            selection_handles: None,
            touch_selection: None,
            touch_selection_hold: None,
            last_click: None,
            pending_callbacks: Vec::new(),
            reported_focus: None,
            reported_hover: None,
            reported_scrolls: HashMap::new(),
            spell_entries: HashMap::new(),
            spell_issues: HashMap::new(),
            spell_requests: Vec::new(),
            spell_revision: 0,
            spell_dirty: false,
            searches: HashMap::new(),
            active_search: None,
            timers,
        };
        ui.initialize_lists();
        let handle = Arc::clone(&ui.resources);
        let mut resources = handle
            .lock()
            .expect("ui resources are not borrowed recursively");
        ui.rebuild(&mut resources);
        ui
    }

    pub fn new_with_images(
        document: Document,
        data: Value,
        viewport: Size,
        images: ImageStore,
    ) -> Self {
        Self::new_with_resources(
            UiResources::shared_with_images(images),
            document,
            data,
            viewport,
        )
    }

    pub fn from_toml(source: &str, viewport: Size) -> Self {
        let file = spes_document::parse_document(source);
        Self::new(file.document, file.data, viewport)
    }

    pub fn from_toml_with_resources(
        resources: Arc<Mutex<UiResources>>,
        source: &str,
        viewport: Size,
    ) -> Self {
        let file = spes_document::parse_document(source);
        Self::new_with_resources(resources, file.document, file.data, viewport)
    }

    pub fn from_toml_with_images(source: &str, viewport: Size, images: ImageStore) -> Self {
        let file = spes_document::parse_document(source);
        Self::new_with_images(file.document, file.data, viewport, images)
    }

    fn with_resources<R>(&mut self, f: impl FnOnce(&mut Self, &mut UiResources) -> R) -> R {
        let handle = Arc::clone(&self.resources);
        let mut resources = handle
            .lock()
            .expect("ui resources are not borrowed recursively");
        let result = f(self, &mut resources);
        self.dispatch_callbacks_with(&mut resources);
        result
    }

    pub fn resources(&self) -> Arc<Mutex<UiResources>> {
        Arc::clone(&self.resources)
    }

    pub fn lock_resources(&self) -> MutexGuard<'_, UiResources> {
        self.resources
            .lock()
            .expect("ui resources are not borrowed recursively")
    }

    fn sync_shared(&mut self, resources: &UiResources) -> bool {
        let mut changed = false;
        if resources.image_revision != self.image_revision {
            self.image_revision = resources.image_revision;
            self.scene_painter.invalidate_images();
            changed = true;
        }
        if resources.atlas.placement() != self.atlas_placement
            || resources.image_atlas.placement() != self.image_placement
        {
            changed = true;
        }
        changed
    }

    fn rebuild(&mut self, resources: &mut UiResources) {
        if let Some(state) = self.reorder.take()
            && let Some(id) = state.indicator
            && self.document.contains(id)
        {
            self.document.remove_node(id);
        }
        self.resolved.clear();
        self.inherited_views.clear();
        self.query_states.clear();
        self.dependencies.clear();
        self.editable_nodes.clear();
        self.scroll_nodes.clear();
        self.list_nodes.clear();
        self.pending_editable.clear();
        self.pending_scrolls.clear();
        self.dirty_lists.clear();
        self.animations.clear();
        self.discrete_pending.clear();
        self.layout_animations.clear();
        self.zoom_layout_skip.clear();
        self.pending_view_transition = None;
        self.view_transition = None;
        for id in self.document.preorder() {
            let active = self.active_queries_for(id);
            let has_variants = self.document.node(id).has_variants();
            if has_variants {
                self.query_states.insert(id, active.clone());
            }
            let node = self.document.node(id);
            let has_animation = node.animation().is_some();
            let is_text_input = node.role().is_text_input();
            let has_list = node.list_source().is_some();
            let dependencies = node_dependencies(node);
            let parent = self
                .document
                .node(id)
                .parent()
                .and_then(|parent| self.resolved.get(&parent));
            let inherited_expected =
                parent.map(|parent| parent.style.inherited_view(parent.effective_zoom));
            let parent_inheritance = parent.map(|parent| (&parent.style, parent.effective_zoom));
            let mut resolved = node.resolve_with_flags_and_variants_inherited(
                &self.store,
                StateFlags::default(),
                &active,
                parent_inheritance,
            );
            if let Some(parent) = self.document.node(id).parent()
                && let Some(parent_resolved) = self.resolved.get(&parent)
            {
                resolved.apply_zoom_factor(parent_resolved.effective_zoom);
            }
            resolved.resolve_color_scheme(self.color_scheme);
            self.inherited_views.insert(id, inherited_expected);
            self.apply_table_node_meta(id, &mut resolved, StateFlags::default(), &active);
            self.apply_tree_node_meta(id, &mut resolved);
            if let Some(name) = node.animation() {
                let specification = self
                    .document
                    .animation(name)
                    .unwrap_or_else(|| panic!("the animation {name:?} is defined"))
                    .clone();
                let base = VisualStyle::of(&resolved.style);
                let mut animation = KeyframeAnimation::new(name.to_string(), specification, base);
                if self.reduce_motion {
                    animation.finish();
                }
                let parent_zoom = self.parent_effective_zoom(id);
                apply_visual_to_resolved(&mut resolved, parent_zoom, &animation.current());
                if animation.is_driven() || (!self.reduce_motion && !animation.is_done()) {
                    self.animations
                        .insert(id, NodeAnimation::Keyframes(Box::new(animation)));
                }
            } else if !has_animation {
                self.apply_starting_transition(id, &mut resolved);
            }
            if is_text_input {
                self.editable_nodes.insert(id);
                self.pending_editable.insert(id);
            }
            if resolved.style.overflow == Overflow::Scroll {
                self.scroll_nodes.insert(id);
                self.pending_scrolls.insert(id);
            }
            if has_list {
                self.list_nodes.insert(id);
                self.dirty_lists.insert(id);
            }
            self.resolved.insert(id, resolved);
            self.dependencies.replace(id, dependencies);
        }
        self.layout.set_color_scheme(self.color_scheme);
        self.layout.rebuild(
            &self.document,
            &self.resolved,
            &mut resources.text,
            self.viewport,
        );
        self.layout.take_changed_rects();
        self.layout.take_scroll_range_changed();
        self.initialize_pointer();
        self.key_pressed = None;
        self.focused = None;
        self.last_editable = None;
        self.focus_visible = false;
        self.focus_ring_dirty = false;
        self.roving_focus.clear();
        self.autofocus_consumed.clear();
        self.edit_session = None;
        self.active_modal = None;
        self.modal_focus.clear();
        self.clock.reset();
        self.paused = false;
        self.relocalize = false;
        self.editors.clear();
        self.rich_editors.clear();
        self.scrolls.clear();
        self.lists.clear();
        self.tables.clear();
        self.table_states.clear();
        self.table_nodes.clear();
        self.table_edit = None;
        self.table_drag = None;
        self.trees.clear();
        self.tree_states.clear();
        self.tree_nodes.clear();
        self.editor_scroll_limits.clear();
        self.events.clear();
        self.ime_preedit = None;
        self.menu_overlay = None;
        self.select_overlay = None;
        self.date_overlay = None;
        self.temporal_edit = None;
        self.image_playback.clear();
        self.image_paused.clear();
        self.menu_bar = None;
        self.menu_scroll_restore.clear();
        self.popover_focus.clear();
        self.touch_selection = None;
        self.touch_selection_hold = None;
        self.selection_handles = None;
        self.pending_callbacks.clear();
        self.reported_focus = None;
        self.reported_hover = None;
        self.reported_scrolls.clear();
        self.spell_entries.clear();
        self.spell_issues.clear();
        self.spell_requests.clear();
        self.searches.clear();
        self.active_search = None;
        self.reconcile_layout(resources, false, false);
        self.sync_popover_focus(resources);
        self.sync_modal_focus(resources);
        self.sync_autofocus(resources);
        self.sync_spelling_state();
        self.scene_painter.invalidate_all();
        self.paint_scene(resources);
        self.document.take_changes();
        self.store.take_dirty();
        self.built_viewport = self.viewport;
        self.built_scale = self.scale;
        self.image_revision = resources.image_revision;
        self.font_revision = resources.font_revision;
        self.generation = 1;
    }

    fn active_queries_for(&self, id: NodeId) -> Vec<String> {
        let node = self.document.node(id);
        let mut active = Vec::new();
        for name in node.variants().keys() {
            let query = self
                .document
                .queries()
                .get(name)
                .unwrap_or_else(|| panic!("the variant query {name:?} is defined"));
            if query.has_size() {
                let size = match query.container() {
                    None => Some(self.viewport),
                    Some(container) => self.query_container_size(container),
                };
                let Some(size) = size else {
                    continue;
                };
                if !query.matches(size.width, size.height) {
                    continue;
                }
            }
            if !query.matches_preferences(self.color_scheme, self.reduce_motion, self.high_contrast)
            {
                continue;
            }
            if let Some(edge) = query.stuck() {
                let container = self.query_container(query.container(), name);
                if !self.layout.stuck_state(container).matches(edge) {
                    continue;
                }
            }
            if let Some(axis) = query.snapped() {
                let container = self.query_container(query.container(), name);
                if !self.query_snapped(container, axis) {
                    continue;
                }
            }
            if let Some(edge) = query.scrollable() {
                let container = self.query_container(query.container(), name);
                let Some(state) = self.scrolls.get(&container) else {
                    continue;
                };
                if !scrollable_matches(state, edge) {
                    continue;
                }
            }
            active.push(name.clone());
        }
        active
    }

    fn query_container(&self, container: Option<&str>, name: &str) -> NodeId {
        let container = container
            .unwrap_or_else(|| panic!("the scroll-state query {name:?} names a container node"));
        self.document
            .find(container)
            .unwrap_or_else(|| panic!("the query {name:?} container node {container:?} is defined"))
    }

    fn query_snapped(&self, id: NodeId, axis: QuerySnapAxis) -> bool {
        let Some(state) = self.scrolls.get(&id) else {
            return false;
        };
        let (x, y) = self.snap_axis_targets(id, state.offset, state.limit);
        let x = x.is_some_and(|target| (target - state.offset.x).abs() <= 0.5);
        let y = y.is_some_and(|target| (target - state.offset.y).abs() <= 0.5);
        match axis {
            QuerySnapAxis::X => x,
            QuerySnapAxis::Y => y,
            QuerySnapAxis::Both => x && y,
        }
    }

    fn query_container_size(&self, name: &str) -> Option<Size> {
        let id = self.document.find(name)?;
        let rect = *self.layout.rect(id)?;
        let resolved = self.resolved.get(&id)?;
        let style = &resolved.style;
        Some(Size::new(
            (rect.size.width - style.border_width.horizontal() - style.padding.horizontal())
                .max(0.0),
            (rect.size.height - style.border_width.vertical() - style.padding.vertical()).max(0.0),
        ))
    }

    fn sync_timeline_animations(&mut self) -> bool {
        let ids: Vec<NodeId> = self
            .animations
            .iter()
            .filter_map(|(id, animation)| animation.is_driven().then_some(*id))
            .collect();
        if ids.is_empty() {
            return false;
        }
        let mut changed = false;
        for id in ids {
            if !self.document.contains(id) || !self.resolved.contains_key(&id) {
                continue;
            }
            let Some(timeline) = self
                .animations
                .get(&id)
                .and_then(NodeAnimation::driven_timeline)
                .cloned()
            else {
                continue;
            };
            let desired = if self.reduce_motion {
                1.0
            } else {
                self.timeline_progress(id, &timeline)
            };
            let (before, after) = {
                let animation = self
                    .animations
                    .get_mut(&id)
                    .expect("the timeline animation exists");
                let before = animation.current();
                if !animation.set_progress(desired) {
                    continue;
                }
                let after = animation.current();
                (before, after)
            };
            if before == after {
                continue;
            }
            let parent_zoom = self.parent_effective_zoom(id);
            let mut zoom_ratio = 1.0;
            if let Some(resolved) = self.resolved.get_mut(&id) {
                zoom_ratio = apply_visual_to_resolved(resolved, parent_zoom, &after);
            }
            if (zoom_ratio - 1.0).abs() > f32::EPSILON {
                self.rescale_descendants_zoom(id, zoom_ratio);
            }
            self.scene_painter.invalidate(id);
            self.layout.update_node(&self.resolved, id, false);
            self.mark_containing_list(id);
            changed = true;
        }
        changed
    }

    fn sync_inheritance(&mut self, resources: &mut UiResources) -> ChangeOutcome {
        let ids = self.document.preorder();
        let mut layout_changed = false;
        let mut scene_changed = false;
        for id in ids {
            if !self.document.contains(id) || !self.resolved.contains_key(&id) {
                continue;
            }
            let expected = self
                .document
                .node(id)
                .parent()
                .and_then(|parent| self.resolved.get(&parent))
                .map(|parent| parent.style.inherited_view(parent.effective_zoom));
            if self.inherited_views.get(&id) != Some(&expected) {
                let outcome = self.recompute_node(resources, id);
                layout_changed |= outcome.layout_changed;
                scene_changed |= outcome.scene_changed;
            }
        }
        ChangeOutcome {
            layout_changed,
            scene_changed,
        }
    }

    fn sync_queries(&mut self, resources: &mut UiResources) -> bool {
        let ids: Vec<NodeId> = self
            .document
            .preorder()
            .into_iter()
            .filter(|id| self.document.node(*id).has_variants() && self.resolved.contains_key(id))
            .collect();
        let mut changed = false;
        for id in ids {
            let next = self.active_queries_for(id);
            if self.query_states.get(&id) == Some(&next) {
                continue;
            }
            self.query_states.insert(id, next);
            let outcome = self.recompute_node(resources, id);
            changed |= outcome.layout_changed || outcome.scene_changed;
        }
        changed
    }

    fn timeline_progress(&self, id: NodeId, timeline: &AnimationTimeline) -> f32 {
        match timeline {
            AnimationTimeline::Time => 0.0,
            AnimationTimeline::Scroll {
                container,
                axis,
                range,
            } => {
                let target =
                    match container {
                        Some(name) => {
                            let container_id = self.document.find(name).unwrap_or_else(|| {
                                panic!("the timeline container {name:?} exists")
                            });
                            let resolved = self.resolved.get(&container_id).unwrap_or_else(|| {
                                panic!("the timeline container {name:?} resolves")
                            });
                            assert!(
                                resolved.style.overflow == Overflow::Scroll,
                                "the scroll timeline container {name:?} is a scroll container"
                            );
                            container_id
                        }
                        None => self.nearest_scroll_ancestor(id).unwrap_or(id),
                    };
                let Some(state) = self.scrolls.get(&target) else {
                    return range.apply(0.0);
                };
                let (offset, limit) = match axis {
                    TimelineAxis::Vertical => (state.offset.y, state.limit.height),
                    TimelineAxis::Horizontal => (state.offset.x, state.limit.width),
                };
                let raw = if limit <= 0.0 {
                    0.0
                } else {
                    (offset / limit).clamp(0.0, 1.0)
                };
                range.apply(raw)
            }
            AnimationTimeline::View {
                container,
                axis,
                range,
            } => {
                let viewport_rect =
                    match container {
                        Some(name) => {
                            let container_id = self.document.find(name).unwrap_or_else(|| {
                                panic!("the timeline container {name:?} exists")
                            });
                            let resolved = self.resolved.get(&container_id).unwrap_or_else(|| {
                                panic!("the timeline container {name:?} resolves")
                            });
                            assert!(
                                resolved.style.overflow == Overflow::Scroll,
                                "the view timeline container {name:?} is a scroll container"
                            );
                            let rect = *self
                                .layout
                                .rect(container_id)
                                .expect("the timeline container has a layout rect");
                            rect.inset(resolved.style.border_width)
                        }
                        None => match self.nearest_scroll_ancestor(id) {
                            Some(ancestor) => {
                                let rect = *self
                                    .layout
                                    .rect(ancestor)
                                    .expect("the scroll container has a layout rect");
                                let resolved = self
                                    .resolved
                                    .get(&ancestor)
                                    .expect("the scroll container is resolved");
                                rect.inset(resolved.style.border_width)
                            }
                            None => Rect::new(0.0, 0.0, self.viewport.width, self.viewport.height),
                        },
                    };
                let Some(node_rect) = self.layout.rect(id).copied() else {
                    return range.apply(0.0);
                };
                let (node_start, node_extent, view_start, view_extent) = match axis {
                    TimelineAxis::Vertical => (
                        node_rect.origin.y,
                        node_rect.size.height,
                        viewport_rect.origin.y,
                        viewport_rect.size.height,
                    ),
                    TimelineAxis::Horizontal => (
                        node_rect.origin.x,
                        node_rect.size.width,
                        viewport_rect.origin.x,
                        viewport_rect.size.width,
                    ),
                };
                let span = (node_extent + view_extent).max(1.0);
                let raw = ((view_start + view_extent - node_start) / span).clamp(0.0, 1.0);
                range.apply(raw)
            }
        }
    }

    fn nearest_scroll_ancestor(&self, id: NodeId) -> Option<NodeId> {
        let mut current = self.document.node(id).parent();
        while let Some(candidate) = current {
            if self
                .resolved
                .get(&candidate)
                .is_some_and(|resolved| resolved.style.overflow == Overflow::Scroll)
            {
                return Some(candidate);
            }
            current = self.document.node(candidate).parent();
        }
        None
    }

    fn sync_fonts(&mut self, resources: &UiResources) -> bool {
        if resources.font_revision == self.font_revision {
            return false;
        }
        self.font_revision = resources.font_revision;
        for id in self.document.preorder() {
            if self.resolved.contains_key(&id) {
                self.layout.update_node(&self.resolved, id, true);
            }
        }
        self.scene_painter.invalidate_all();
        true
    }

    fn mark_containing_list(&mut self, id: NodeId) {
        let mut current = Some(id);
        while let Some(node_id) = current {
            if !self.document.contains(node_id) {
                break;
            }
            let node = self.document.node(node_id);
            if node.list_source().is_some() {
                self.dirty_lists.insert(node_id);
                break;
            }
            current = node.parent();
        }
    }

    fn mark_lists_for_rects(&mut self) {
        for id in self.layout.take_changed_rects() {
            self.mark_containing_list(id);
        }
    }

    fn forget_node(&mut self, id: NodeId) {
        self.resolved.remove(&id);
        self.inherited_views.remove(&id);
        self.query_states.remove(&id);
        self.dependencies.remove(id);
        if self.last_click.is_some_and(|record| record.node == id) {
            self.last_click = None;
        }
        if self.last_editable == Some(id) {
            self.last_editable = None;
        }
        self.editable_nodes.remove(&id);
        self.scroll_nodes.remove(&id);
        self.list_nodes.remove(&id);
        self.pending_editable.remove(&id);
        self.pending_scrolls.remove(&id);
        self.dirty_lists.remove(&id);
        self.animations.remove(&id);
        self.discrete_pending.remove(&id);
        self.layout_animations.remove(&id);
        self.layout.clear_local_override(id);
        self.editors.remove(&id);
        self.rich_editors.remove(&id);
        self.spell_entries.remove(&id);
        self.spell_issues.remove(&id);
        self.searches.remove(&id);
        if self.active_search == Some(id) {
            self.active_search = None;
        }
        self.scrolls.remove(&id);
        self.tables.remove(&id);
        self.table_states.remove(&id);
        self.table_nodes.remove(&id);
        if self
            .table_edit
            .as_ref()
            .is_some_and(|edit| edit.editor == id || edit.cell == id)
        {
            self.table_edit = None;
        }
        self.tree_nodes.remove(&id);
        if let Some(mut view) = self.trees.remove(&id) {
            for root in view.take_recycled() {
                if self.document.contains(root) {
                    self.document.discard_list_item(root);
                }
            }
        }
        self.tree_states.remove(&id);
        if self
            .table_drag
            .as_ref()
            .is_some_and(|drag| drag.target() == id)
        {
            self.table_drag = None;
        }
        self.editor_scroll_limits.remove(&id);
        self.scene_painter.forget(id);
        if let Some(mut view) = self.lists.remove(&id) {
            for root in view.take_recycled() {
                if self.document.contains(root) {
                    self.document.discard_list_item(root);
                }
            }
        }
        self.pointer_invalidated(id);
        if self.key_pressed == Some(id) {
            self.key_pressed = None;
        }
        if self.focused == Some(id) {
            self.focused = None;
            self.sync_temporal_focus(None);
            self.focus_visible = false;
            self.focus_ring_dirty = true;
        }
        self.roving_focus.retain(|container, owner| {
            *container != id && *owner != id && self.document.contains(*container)
        });
    }

    fn reconcile_layout(
        &mut self,
        resources: &mut UiResources,
        mut layout_changed: bool,
        mut scene_changed: bool,
    ) -> bool {
        self.mark_lists_for_rects();
        for _ in 0..8 {
            if layout_changed {
                self.layout.compute(
                    &self.document,
                    &self.resolved,
                    &mut resources.text,
                    self.viewport,
                );
                layout_changed = false;
                scene_changed = true;
                for id in self.layout.take_scroll_range_changed() {
                    if self.scroll_nodes.contains(&id) {
                        self.pending_scrolls.insert(id);
                    }
                }
                self.mark_lists_for_rects();
            }
            let inherited = self.sync_inheritance(resources);
            layout_changed |= inherited.layout_changed;
            scene_changed |= inherited.scene_changed;
            if self.sync_queries(resources) {
                layout_changed = true;
                scene_changed = true;
            }
            if self.sync_layout_animations() {
                scene_changed = true;
            }
            if self.sync_auxiliary(resources) {
                self.layout.refresh_scrolled(&self.document);
                scene_changed = true;
                self.mark_lists_for_rects();
            }
            let inherited = self.sync_inheritance(resources);
            layout_changed |= inherited.layout_changed;
            scene_changed |= inherited.scene_changed;
            if self.sync_queries(resources) {
                layout_changed = true;
                scene_changed = true;
            }
            let outcome = self.sync_lists(resources);
            layout_changed |= outcome.layout_changed;
            scene_changed |= outcome.scene_changed;
            self.mark_lists_for_rects();
            if self.sync_timeline_animations() {
                scene_changed = true;
            }
            let inherited = self.sync_inheritance(resources);
            layout_changed |= inherited.layout_changed;
            scene_changed |= inherited.scene_changed;
            if !layout_changed && self.dirty_lists.is_empty() {
                if self
                    .layout
                    .refresh_transforms(&self.document, &self.resolved)
                {
                    scene_changed = true;
                }
                if self.sync_popover_layout() {
                    self.layout
                        .refresh_transforms(&self.document, &self.resolved);
                    scene_changed = true;
                }
                if self.sync_select_layout() {
                    self.layout
                        .refresh_transforms(&self.document, &self.resolved);
                    scene_changed = true;
                }
                if self.sync_date_layout() {
                    self.layout
                        .refresh_transforms(&self.document, &self.resolved);
                    scene_changed = true;
                }
                return scene_changed;
            }
        }
        panic!("layout reconciliation did not converge");
    }

    pub fn update(&mut self) {
        self.with_resources(|ui, resources| ui.update_with(resources));
    }

    fn update_with(&mut self, resources: &mut UiResources) {
        if let Some(focused) = self.focused
            && self.is_editable(focused)
        {
            self.last_editable = Some(focused);
        }
        resources.poll_images();
        self.sync_client_menu_bar();
        self.sync_menu_overlay_with(resources);
        self.sync_select_overlay_with();
        self.sync_date_overlay_with();
        self.sync_tooltip_with(resources);
        let changes = self.document.take_changes();
        let dirty_paths = self.store.take_dirty();
        let viewport_changed = self.viewport != self.built_viewport;
        let scale_changed = self.scale != self.built_scale;
        if viewport_changed || scale_changed {
            self.scene_painter.invalidate_all();
        }
        if viewport_changed {
            self.dirty_lists.extend(self.list_nodes.iter().copied());
        }
        let font_changed = self.sync_fonts(resources);
        let mut layout_changed = viewport_changed || font_changed;
        let mut scene_changed = viewport_changed
            || scale_changed
            || font_changed
            || self.sync_shared(resources)
            || std::mem::take(&mut self.spell_dirty);
        for change in changes {
            match change {
                DocumentChange::Added { parent, id } => {
                    self.resolve_fresh(id);
                    self.layout
                        .insert_node(&self.document, &self.resolved, id, parent);
                    layout_changed = true;
                    scene_changed = true;
                    self.mark_containing_list(parent);
                }
                DocumentChange::Removed {
                    parent, subtree, ..
                } => {
                    for id in &subtree {
                        self.forget_node(*id);
                    }
                    self.layout.remove_subtree(&self.document, parent, &subtree);
                    layout_changed = true;
                    scene_changed = true;
                    self.mark_containing_list(parent);
                }
                DocumentChange::NodeChanged(id) => {
                    let outcome = self.recompute_node(resources, id);
                    layout_changed |= outcome.layout_changed;
                    scene_changed |= outcome.scene_changed;
                }
            }
        }
        if !dirty_paths.is_empty() {
            let affected = self.dependencies.affected(&dirty_paths);
            let mut affected: Vec<NodeId> = affected.into_iter().collect();
            affected.sort_by_key(|id| id.as_u64());
            let lists: Vec<NodeId> = affected
                .iter()
                .copied()
                .filter(|id| self.document.contains(*id) && self.list_nodes.contains(id))
                .collect();
            for id in &lists {
                if !self.resolved.contains_key(id) {
                    continue;
                }
                let outcome = self.recompute_node(resources, *id);
                layout_changed |= outcome.layout_changed;
                scene_changed |= outcome.scene_changed;
            }
            if !lists.is_empty() {
                scene_changed |= self.reconcile_layout(resources, layout_changed, scene_changed);
                layout_changed = false;
            }
            for id in affected {
                if self.list_nodes.contains(&id)
                    || !self.document.contains(id)
                    || !self.resolved.contains_key(&id)
                {
                    continue;
                }
                let outcome = self.recompute_node(resources, id);
                layout_changed |= outcome.layout_changed;
                scene_changed |= outcome.scene_changed;
            }
        }
        if std::mem::take(&mut self.relocalize) {
            let ids = self.document.preorder();
            for id in ids {
                if self.document.contains(id) && self.resolved.contains_key(&id) {
                    let outcome = self.recompute_node(resources, id);
                    layout_changed |= outcome.layout_changed;
                    scene_changed |= outcome.scene_changed;
                }
            }
        }
        scene_changed |= std::mem::take(&mut self.focus_ring_dirty);
        scene_changed |= self.sync_spelling_state();
        let reconciled = self.reconcile_layout(resources, layout_changed, scene_changed);
        let popover_focus_changed = self.sync_popover_focus(resources);
        let modal_focus_changed = self.sync_modal_focus(resources);
        let autofocus_changed = self.sync_autofocus(resources);
        let view_transition_started = self.activate_pending_view_transition();
        if reconciled
            || modal_focus_changed
            || popover_focus_changed
            || autofocus_changed
            || view_transition_started
        {
            self.paint_scene(resources);
            self.generation += 1;
        }
        self.built_viewport = self.viewport;
        self.built_scale = self.scale;
        if self.apply_menu_scroll_restore() {
            self.reconcile_layout(resources, false, true);
            self.paint_scene(resources);
            self.generation += 1;
        }
        if self.sync_tooltip_with(resources) {
            self.update_with(resources);
        }
    }

    fn sync_auxiliary(&mut self, resources: &mut UiResources) -> bool {
        let editable: Vec<NodeId> = self.pending_editable.drain().collect();
        for id in editable {
            if !self.document.contains(id) || !self.editable_nodes.contains(&id) {
                continue;
            }
            if let Some(document) = self
                .resolved
                .get(&id)
                .and_then(|resolved| resolved.document.clone())
            {
                self.sync_rich_editor(id, &document, false);
                continue;
            }
            let masked = self.document.node(id).role().is_password();
            let Some((text, rich, format)) = self.resolved.get(&id).map(|resolved| {
                let base = &resolved.style.text;
                let rich = resolved
                    .spans
                    .iter()
                    .map(|span| (span.text.clone(), text_format_with_patch(base, &span.style)))
                    .collect::<Vec<_>>();
                (
                    resolved.text.clone().unwrap_or_default(),
                    rich,
                    text_format(base),
                )
            }) else {
                continue;
            };
            let single_line = self.document.node(id).role() != Role::MultilineTextInput;
            match self.editors.entry(id) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let mut editor = if rich.is_empty() {
                        TextEditor::new(&mut resources.text, &text, &format, None)
                    } else {
                        TextEditor::new_rich(&mut resources.text, &rich, &format, None)
                    };
                    editor.set_masked(masked);
                    editor.set_single_line(single_line);
                    entry.insert(editor);
                }
                std::collections::hash_map::Entry::Occupied(_) => {
                    self.sync_editor(resources, id, &text, &rich, &format, false);
                }
            }
        }
        let scrolls: Vec<NodeId> = self.pending_scrolls.drain().collect();
        let mut scroll_updated = false;
        for id in scrolls {
            if !self.document.contains(id) || !self.scroll_nodes.contains(&id) {
                continue;
            }
            let range = self.layout.scroll_range(id);
            let offset = {
                let state = self
                    .scrolls
                    .entry(id)
                    .or_insert_with(|| ScrollState::new(range));
                if state.sync_limit(range) {
                    Some(state.offset)
                } else {
                    None
                }
            };
            if let Some(offset) = offset
                && self.layout.set_scroll_offset(id, offset)
            {
                scroll_updated = true;
            }
        }
        scroll_updated |= self.apply_select_pending_scroll();
        scroll_updated
    }

    fn sync_editor(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        text: &str,
        rich: &[(String, spes_text::TextFormat)],
        format: &spes_text::TextFormat,
        external: bool,
    ) {
        let masked = self.document.node(id).role().is_password();
        let single_line = self.document.node(id).role() != Role::MultilineTextInput;
        let Some(editor) = self.editors.get_mut(&id) else {
            let mut editor = if rich.is_empty() {
                TextEditor::new(&mut resources.text, text, format, None)
            } else {
                TextEditor::new_rich(&mut resources.text, rich, format, None)
            };
            editor.set_masked(masked);
            editor.set_single_line(single_line);
            self.editors.insert(id, editor);
            return;
        };
        editor.set_masked(masked);
        editor.set_single_line(single_line);
        if external {
            if editor.cancel_preedit() {
                self.ime_preedit = None;
            }
            if rich.is_empty() {
                editor.set_format(&mut resources.text, format);
                editor.set_text(&mut resources.text, text);
            } else {
                editor.set_rich_text(rich, format);
            }
            return;
        }
        editor.set_format(&mut resources.text, format);
        if editor.has_preedit() {
            return;
        }
        if editor.content() != text {
            if rich.is_empty() {
                editor.set_text(&mut resources.text, text);
            } else {
                editor.set_rich_text(rich, format);
            }
        }
    }

    pub fn advance(&mut self, seconds: f32) -> bool {
        self.with_resources(|ui, resources| ui.advance_with(resources, seconds))
    }

    fn advance_with(&mut self, resources: &mut UiResources, seconds: f32) -> bool {
        assert!(
            seconds.is_finite() && seconds >= 0.0,
            "the frame delta is a finite non-negative duration"
        );
        if seconds == 0.0 {
            return self.is_animating();
        }
        if self.paused {
            return false;
        }
        resources.poll_images();
        let delta = self.clock.advance(seconds);
        self.advance_timers_with(resources, seconds);
        let image_changed = self.advance_images_with(resources, delta.elapsed_ms);
        if self.tooltip.is_some() {
            self.update_with(resources);
        }
        self.advance_menu_with(resources);
        self.step_reorder_hold_with(resources, delta.elapsed_ms);
        self.advance_selection_with(resources, delta.elapsed_ms);
        let ids: Vec<NodeId> = self.animations.keys().copied().collect();
        let font_changed = self.sync_fonts(resources);
        let mut scene_changed = self.sync_shared(resources) || font_changed || image_changed;
        let mut transform_changed = false;
        let mut animation_layout_changed = false;
        let layout_animation_changed = self.step_layout_animations(delta);
        if layout_animation_changed {
            scene_changed = true;
        }
        let (view_transition_changed, view_transition_finished) = self.step_view_transition(delta);
        if view_transition_finished {
            self.view_transition = None;
        }
        if view_transition_changed || view_transition_finished {
            scene_changed = true;
            transform_changed = true;
        }
        for id in ids {
            let mut completed = None;
            let mut visual = None;
            let done;
            {
                let animation = self.animations.get_mut(&id).expect("the animation exists");
                if animation.is_driven() || animation.is_paused_keyframe() {
                    continue;
                }
                let before = animation.current();
                animation.step(delta);
                done = animation.is_done();
                let after = if done {
                    animation.end_style()
                } else {
                    animation.current()
                };
                if before != after {
                    visual = Some(after);
                }
                if done {
                    completed = animation.keyframe_name().map(str::to_string);
                }
            }
            let mut updated = false;
            if let Some(after) = visual {
                let parent_zoom = self.parent_effective_zoom(id);
                let mut zoom_ratio = 1.0;
                if let Some(resolved) = self.resolved.get_mut(&id) {
                    zoom_ratio = apply_visual_to_resolved(resolved, parent_zoom, &after);
                    self.scene_painter.invalidate(id);
                    scene_changed = true;
                    updated = true;
                }
                if (zoom_ratio - 1.0).abs() > f32::EPSILON {
                    self.rescale_descendants_zoom(id, zoom_ratio);
                    animation_layout_changed = true;
                }
            }
            if done {
                self.animations.remove(&id);
                if let Some(target) = self.discrete_pending.remove(&id)
                    && let Some(resolved) = self.resolved.get_mut(&id)
                {
                    resolved.visible = target.visible;
                    resolved.style.display = target.display;
                    resolved.style.visibility = target.visibility;
                    self.scene_painter.invalidate(id);
                    scene_changed = true;
                    updated = true;
                }
            }
            if let Some(name) = completed {
                self.queue_animation_end(id, &name);
            }
            if updated {
                animation_layout_changed |= self.layout.update_node(&self.resolved, id, false);
                transform_changed = true;
            }
        }
        let mut scroll_moved = false;
        if let Some(state) = self.reorder.as_ref()
            && state.active
            && state.auto_scroll != Point::ZERO
        {
            let list = state.target_list;
            let speed = state.auto_scroll;
            let seconds = delta.fixed_steps as f32 * delta.fixed_step;
            if seconds > 0.0 {
                let changed = if let Some(scroll) = self.scrolls.get_mut(&list) {
                    let next = Point::new(
                        scroll.offset.x + speed.x * seconds,
                        scroll.offset.y + speed.y * seconds,
                    );
                    scroll.scroll_to(next).then_some(scroll.offset)
                } else {
                    None
                };
                if let Some(offset) = changed
                    && self.layout.set_scroll_offset(list, offset)
                {
                    scroll_moved = true;
                }
            }
        }
        let scroll_ids: Vec<NodeId> = self.scrolls.keys().copied().collect();
        for id in &scroll_ids {
            let stepped = {
                let Some(state) = self.scrolls.get_mut(id) else {
                    continue;
                };
                if !state.is_active() {
                    continue;
                }
                let changed = state.step_fixed(delta.fixed_step, delta.fixed_steps);
                (changed, state.offset)
            };
            if stepped.0 && self.layout.set_scroll_offset(*id, stepped.1) {
                scroll_moved = true;
            }
        }
        if scroll_moved {
            self.layout.refresh_scrolled(&self.document);
        }
        let mut snapped = false;
        for id in &scroll_ids {
            let Some(state) = self.scrolls.get(id) else {
                continue;
            };
            if !state.is_resting() {
                continue;
            }
            let offset = state.offset;
            let limit = state.limit;
            let Some(target) = self.snap_target_for(*id, offset, limit) else {
                continue;
            };
            if self.reduce_motion {
                let moved = {
                    let state = self.scrolls.get_mut(id).expect("the scroll state exists");
                    if state.scroll_to(target) {
                        Some(state.offset)
                    } else {
                        None
                    }
                };
                if let Some(offset) = moved
                    && self.layout.set_scroll_offset(*id, offset)
                {
                    snapped = true;
                }
            } else if let Some(state) = self.scrolls.get_mut(id) {
                state.snap_to(target);
            }
        }
        if snapped {
            scroll_moved = true;
            self.layout.refresh_scrolled(&self.document);
        }
        if scroll_moved
            || transform_changed
            || font_changed
            || layout_animation_changed
            || animation_layout_changed
        {
            scene_changed = self.reconcile_layout(
                resources,
                font_changed || animation_layout_changed,
                scene_changed,
            );
        }
        if scroll_moved
            && let Some((pointer, position)) = self
                .reorder
                .as_ref()
                .filter(|state| state.active)
                .map(|state| (state.pointer, state.position))
        {
            self.advance_reorder_with(resources, pointer, position);
        }
        if scene_changed {
            self.paint_scene(resources);
            self.generation += 1;
        }
        if self.tooltip.is_some() && (scroll_moved || self.tooltip_pending()) {
            self.update_with(resources);
        }
        self.is_animating()
    }

    pub fn is_animating(&self) -> bool {
        if self.paused {
            return false;
        }
        self.animations.values().any(NodeAnimation::is_animating)
            || !self.layout_animations.is_empty()
            || self.view_transition.is_some()
            || self.scrolls.values().any(ScrollState::is_active)
            || self.menu_pending()
            || self.tooltip_pending()
            || self.reorder.as_ref().is_some_and(|state| {
                (state.touch && !state.active) || state.auto_scroll != Point::ZERO
            })
            || self.selection_auto_scrolling()
            || self.images_animating()
    }

    pub fn motion_time(&self) -> f32 {
        (self.clock.elapsed_ms() / 1000.0) as f32
    }

    pub fn image_revision(&self) -> u64 {
        self.image_revision
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn reduce_motion(&self) -> bool {
        self.reduce_motion
    }

    pub fn set_reduce_motion(&mut self, reduce: bool) {
        self.with_resources(|ui, resources| ui.set_reduce_motion_with(resources, reduce));
    }

    fn set_reduce_motion_with(&mut self, resources: &mut UiResources, reduce: bool) {
        if self.reduce_motion == reduce {
            return;
        }
        self.reduce_motion = reduce;
        if !reduce {
            self.update_with(resources);
            if self.sync_timeline_animations() {
                self.reconcile_layout(resources, false, true);
                self.paint_scene(resources);
                self.generation += 1;
            }
            return;
        }
        if self.reset_image_playback() {
            self.scene_painter.invalidate_images();
            self.paint_scene(resources);
            self.generation += 1;
        }
        self.pending_view_transition = None;
        let mut changed = self.discard_view_transition();
        let mut reduced_layout_changed = false;
        self.update_with(resources);
        let animation_ids: Vec<NodeId> = self.animations.keys().copied().collect();
        let mut completed = Vec::new();
        for id in animation_ids {
            let mut animation = self.animations.remove(&id).expect("the animation exists");
            if let Some(name) = animation.finite_keyframe_name() {
                completed.push((id, name.to_string()));
            }
            animation.finish();
            let style = animation.end_style();
            let parent_zoom = self.parent_effective_zoom(id);
            let mut zoom_ratio = 1.0;
            if let Some(resolved) = self.resolved.get_mut(&id) {
                zoom_ratio = apply_visual_to_resolved(resolved, parent_zoom, &style);
                if let Some(target) = self.discrete_pending.remove(&id) {
                    resolved.visible = target.visible;
                    resolved.style.display = target.display;
                    resolved.style.visibility = target.visibility;
                }
                self.scene_painter.invalidate(id);
                reduced_layout_changed |= self.layout.update_node(&self.resolved, id, false);
                changed = true;
            }
            if (zoom_ratio - 1.0).abs() > f32::EPSILON {
                self.rescale_descendants_zoom(id, zoom_ratio);
                reduced_layout_changed = true;
            }
            if animation.is_driven() {
                self.animations.insert(
                    id,
                    NodeAnimation::Keyframes(match animation {
                        NodeAnimation::Keyframes(keyframes) => keyframes,
                        NodeAnimation::Transition(_) => unreachable!("the animation is driven"),
                    }),
                );
            }
        }
        for (id, name) in completed {
            self.queue_animation_end(id, &name);
        }
        if self.clear_layout_animations() {
            changed = true;
        }
        let scroll_ids: Vec<NodeId> = self.scrolls.keys().copied().collect();
        let mut scroll_moved = false;
        for id in scroll_ids {
            let Some(state) = self.scrolls.get_mut(&id) else {
                continue;
            };
            let before = state.offset;
            state.finish();
            if state.offset != before && self.layout.set_scroll_offset(id, state.offset) {
                scroll_moved = true;
            }
        }
        if scroll_moved {
            self.layout.refresh_scrolled(&self.document);
        }
        if changed || scroll_moved || reduced_layout_changed {
            self.reconcile_layout(resources, reduced_layout_changed, true);
            self.paint_scene(resources);
            self.generation += 1;
        }
    }

    pub fn play_animation(&mut self, node: NodeId, name: &str) -> bool {
        self.with_resources(|ui, resources| ui.play_animation_with(resources, node, name))
    }

    fn play_animation_with(
        &mut self,
        resources: &mut UiResources,
        node: NodeId,
        name: &str,
    ) -> bool {
        self.update_with(resources);
        assert!(
            self.document.contains(node),
            "the animated node {node:?} is part of the document"
        );
        let specification = self
            .document
            .animation(name)
            .unwrap_or_else(|| panic!("the animation {name:?} is defined"))
            .clone();
        assert!(
            specification.is_time_based(),
            "a timeline-driven animation is controlled by its timeline"
        );
        let finite = specification.total_duration_ms().is_some();
        let Some(resolved) = self.resolved.get(&node) else {
            return false;
        };
        let base = VisualStyle::of(&resolved.style);
        let mut animation = KeyframeAnimation::new(name.to_string(), specification, base);
        if self.reduce_motion {
            animation.finish();
        }
        let style = animation.current();
        let parent_zoom = self.parent_effective_zoom(node);
        let mut zoom_ratio = 1.0;
        if let Some(resolved) = self.resolved.get_mut(&node) {
            zoom_ratio = apply_visual_to_resolved(resolved, parent_zoom, &style);
        }
        if (zoom_ratio - 1.0).abs() > f32::EPSILON {
            self.rescale_descendants_zoom(node, zoom_ratio);
        }
        self.scene_painter.invalidate(node);
        if self.reduce_motion || animation.is_done() {
            self.animations.remove(&node);
        } else {
            self.animations
                .insert(node, NodeAnimation::Keyframes(Box::new(animation)));
        }
        self.layout.update_node(&self.resolved, node, false);
        self.mark_containing_list(node);
        self.reconcile_layout(resources, false, true);
        self.paint_scene(resources);
        self.generation += 1;
        if self.reduce_motion && finite {
            self.queue_animation_end(node, name);
        }
        true
    }

    pub fn pause_animation(&mut self, node: NodeId) -> bool {
        self.set_animation_paused(node, true)
    }

    pub fn resume_animation(&mut self, node: NodeId) -> bool {
        self.set_animation_paused(node, false)
    }

    fn set_animation_paused(&mut self, node: NodeId, paused: bool) -> bool {
        let Some(NodeAnimation::Keyframes(animation)) = self.animations.get_mut(&node) else {
            return false;
        };
        animation.set_paused(paused)
    }

    pub fn animation_paused(&self, node: NodeId) -> Option<bool> {
        match self.animations.get(&node)? {
            NodeAnimation::Keyframes(animation) if !animation.is_driven() => {
                Some(animation.is_paused())
            }
            _ => None,
        }
    }

    pub fn set_animation_rate(&mut self, node: NodeId, rate: f32) -> bool {
        assert!(
            rate.is_finite() && rate > 0.0,
            "animation playback rate is finite and positive"
        );
        let Some(NodeAnimation::Keyframes(animation)) = self.animations.get_mut(&node) else {
            return false;
        };
        animation.set_rate(rate)
    }

    pub fn animation_rate(&self, node: NodeId) -> Option<f32> {
        match self.animations.get(&node)? {
            NodeAnimation::Keyframes(animation) if !animation.is_driven() => Some(animation.rate()),
            _ => None,
        }
    }

    pub fn animation_time(&self, node: NodeId) -> Option<f32> {
        match self.animations.get(&node)? {
            NodeAnimation::Keyframes(animation) if !animation.is_driven() => {
                Some(animation.elapsed_ms())
            }
            _ => None,
        }
    }

    pub fn seek_animation(&mut self, node: NodeId, elapsed_ms: f32) -> bool {
        self.with_resources(|ui, resources| ui.seek_animation_with(resources, node, elapsed_ms))
    }

    fn seek_animation_with(
        &mut self,
        resources: &mut UiResources,
        node: NodeId,
        elapsed_ms: f32,
    ) -> bool {
        assert!(
            elapsed_ms.is_finite() && elapsed_ms >= 0.0,
            "animation seek time is finite and non-negative"
        );
        self.update_with(resources);
        let eligible = matches!(
            self.animations.get(&node),
            Some(NodeAnimation::Keyframes(animation)) if !animation.is_driven()
        );
        if !eligible {
            return false;
        }
        let Some(NodeAnimation::Keyframes(mut animation)) = self.animations.remove(&node) else {
            unreachable!("the eligible keyframe animation exists");
        };
        let name = animation.name().to_string();
        let before = animation.current();
        let before_time = animation.elapsed_ms();
        let completed = animation.seek(elapsed_ms);
        let moved = animation.elapsed_ms() != before_time;
        let after = if completed {
            animation.end_style()
        } else {
            animation.current()
        };
        if !moved && !completed {
            self.animations
                .insert(node, NodeAnimation::Keyframes(animation));
            return false;
        }
        if completed {
            self.queue_animation_end(node, &name);
        } else {
            self.animations
                .insert(node, NodeAnimation::Keyframes(animation));
        }
        let visual_changed = before != after;
        if visual_changed {
            let parent_zoom = self.parent_effective_zoom(node);
            let mut zoom_ratio = 1.0;
            if let Some(resolved) = self.resolved.get_mut(&node) {
                zoom_ratio = apply_visual_to_resolved(resolved, parent_zoom, &after);
                self.scene_painter.invalidate(node);
            }
            if (zoom_ratio - 1.0).abs() > f32::EPSILON {
                self.rescale_descendants_zoom(node, zoom_ratio);
            }
            self.layout.update_node(&self.resolved, node, false);
            self.mark_containing_list(node);
            self.reconcile_layout(resources, false, true);
            self.paint_scene(resources);
            self.generation += 1;
        }
        true
    }

    fn state_flags(&self, id: NodeId) -> StateFlags {
        StateFlags {
            hovered: self.is_hovered(id),
            active: self.is_pressed(id) || self.key_pressed == Some(id),
            focused: self.focused == Some(id),
            disabled: false,
            invalid: false,
            dragover: self.drag_target == Some(id),
        }
    }

    fn apply_starting_transition(&mut self, id: NodeId, resolved: &mut ResolvedNode) -> bool {
        if self.reduce_motion || !resolved_rendered(resolved) {
            return false;
        }
        let node = self.document.node(id);
        let transition = node.transition();
        if !transition_animatable(transition) || node.starting_style().is_none() {
            return false;
        }
        let target = VisualStyle::of(&resolved.style);
        let starting = node.resolve_starting_style(&self.store, &resolved.style, self.color_scheme);
        let animation = VisualAnimation::new(VisualStyle::of(&starting), target, transition);
        if animation.is_done() {
            return false;
        }
        let parent_zoom = self
            .document
            .node(id)
            .parent()
            .and_then(|parent| self.resolved.get(&parent))
            .map_or(1.0, |parent| parent.effective_zoom);
        apply_visual_to_resolved(resolved, parent_zoom, &animation.current());
        self.animations
            .insert(id, NodeAnimation::Transition(Box::new(animation)));
        true
    }

    fn resolve_fresh(&mut self, id: NodeId) {
        let active = self.active_queries_for(id);
        if self.document.node(id).has_variants() {
            self.query_states.insert(id, active.clone());
        } else {
            self.query_states.remove(&id);
        }
        let flags = self.state_flags(id);
        let (
            mut resolved,
            dependencies,
            is_text_input,
            has_list,
            animation_name,
            inherited_expected,
        ) = {
            let node = self.document.node(id);
            let parent_resolved = self
                .document
                .node(id)
                .parent()
                .and_then(|parent| self.resolved.get(&parent));
            let inherited_expected =
                parent_resolved.map(|parent| parent.style.inherited_view(parent.effective_zoom));
            let parent_inheritance =
                parent_resolved.map(|parent| (&parent.style, parent.effective_zoom));
            (
                node.resolve_with_flags_and_variants_inherited(
                    &self.store,
                    flags,
                    &active,
                    parent_inheritance,
                ),
                node_dependencies(node),
                node.role().is_text_input(),
                node.list_source().is_some(),
                node.animation().map(str::to_string),
                inherited_expected,
            )
        };
        if let Some(parent) = self.document.node(id).parent()
            && let Some(parent_resolved) = self.resolved.get(&parent)
        {
            resolved.apply_zoom_factor(parent_resolved.effective_zoom);
        }
        resolved.resolve_color_scheme(self.color_scheme);
        self.animations.remove(&id);
        self.discrete_pending.remove(&id);
        if let Some(name) = animation_name {
            let specification = self
                .document
                .animation(&name)
                .unwrap_or_else(|| panic!("the animation {name:?} is defined"))
                .clone();
            let base = VisualStyle::of(&resolved.style);
            let mut animation = KeyframeAnimation::new(name, specification, base);
            if self.reduce_motion {
                animation.finish();
            }
            let parent_zoom = self.parent_effective_zoom(id);
            apply_visual_to_resolved(&mut resolved, parent_zoom, &animation.current());
            if animation.is_driven() || (!self.reduce_motion && !animation.is_done()) {
                self.animations
                    .insert(id, NodeAnimation::Keyframes(Box::new(animation)));
            }
        } else {
            self.apply_starting_transition(id, &mut resolved);
        }
        self.apply_table_node_meta(id, &mut resolved, flags, &active);
        self.apply_tree_node_meta(id, &mut resolved);
        self.apply_temporal_meta(id, &mut resolved);
        if is_text_input {
            self.editable_nodes.insert(id);
            self.pending_editable.insert(id);
        }
        if resolved.style.overflow == Overflow::Scroll {
            self.scroll_nodes.insert(id);
            self.pending_scrolls.insert(id);
        } else {
            self.scroll_nodes.remove(&id);
            self.pending_scrolls.remove(&id);
            self.scrolls.remove(&id);
        }
        if has_list {
            self.list_nodes.insert(id);
            self.dirty_lists.insert(id);
        }
        self.dependencies.replace(id, dependencies);
        self.resolved.insert(id, resolved);
        self.inherited_views.insert(id, inherited_expected);
        self.scene_painter.invalidate(id);
        self.mark_containing_list(id);
    }

    fn recompute_node(&mut self, resources: &mut UiResources, id: NodeId) -> ChangeOutcome {
        let old = self
            .resolved
            .get(&id)
            .unwrap_or_else(|| panic!("node {id:?} is resolved"))
            .clone();
        let flags = self.state_flags(id);
        let active = self.query_states.get(&id).cloned().unwrap_or_default();
        let (
            mut resolved,
            dependencies,
            transition,
            allow_discrete,
            is_text_input,
            is_list,
            inherited_expected,
        ) = {
            let node = self.document.node(id);
            let parent_resolved = self
                .document
                .node(id)
                .parent()
                .and_then(|parent| self.resolved.get(&parent));
            let inherited_expected =
                parent_resolved.map(|parent| parent.style.inherited_view(parent.effective_zoom));
            let parent_inheritance =
                parent_resolved.map(|parent| (&parent.style, parent.effective_zoom));
            (
                node.resolve_with_flags_and_variants_inherited(
                    &self.store,
                    flags,
                    &active,
                    parent_inheritance,
                ),
                node_dependencies(node),
                node.transition(),
                node.transition_discrete(),
                node.role().is_text_input(),
                node.list_source().is_some(),
                inherited_expected,
            )
        };
        if let Some(parent) = self.document.node(id).parent()
            && let Some(parent_resolved) = self.resolved.get(&parent)
        {
            resolved.apply_zoom_factor(parent_resolved.effective_zoom);
        }
        resolved.resolve_color_scheme(self.color_scheme);
        self.apply_table_node_meta(id, &mut resolved, flags, &active);
        self.apply_tree_node_meta(id, &mut resolved);
        self.apply_temporal_meta(id, &mut resolved);
        let parent_zoom = self.parent_effective_zoom(id);
        let target_visual = VisualStyle::of(&resolved.style);
        let current_visual = VisualStyle::of(&old.style);
        let animatable = transition_animatable(transition);
        let was_rendered = resolved_rendered(&old);
        let will_render = resolved_rendered(&resolved);
        let discrete = allow_discrete && animatable && !self.reduce_motion;
        let hold_visibility = discrete
            && old.style.visibility == Visibility::Visible
            && resolved.style.visibility != Visibility::Visible;
        let mut exiting = false;
        if discrete {
            match self.discrete_pending.entry(id) {
                Entry::Occupied(mut entry) => {
                    if will_render && !hold_visibility {
                        entry.remove();
                    } else {
                        exiting = !will_render;
                        entry.insert(DiscreteTarget {
                            visible: resolved.visible,
                            display: resolved.style.display,
                            visibility: resolved.style.visibility,
                        });
                        if !will_render {
                            resolved.visible = old.visible;
                            resolved.style.display = if old.style.display != Display::None {
                                old.style.display
                            } else {
                                resolved.style.display
                            };
                        }
                        if hold_visibility {
                            resolved.style.visibility = Visibility::Visible;
                        }
                    }
                }
                Entry::Vacant(entry) => {
                    if was_rendered && !will_render || hold_visibility {
                        exiting = was_rendered && !will_render;
                        entry.insert(DiscreteTarget {
                            visible: resolved.visible,
                            display: resolved.style.display,
                            visibility: resolved.style.visibility,
                        });
                        if !will_render {
                            resolved.visible = old.visible;
                            resolved.style.display = if old.style.display != Display::None {
                                old.style.display
                            } else {
                                resolved.style.display
                            };
                        }
                        if hold_visibility {
                            resolved.style.visibility = Visibility::Visible;
                        }
                    }
                }
            }
        } else {
            self.discrete_pending.remove(&id);
        }
        let entering = !was_rendered && will_render && !exiting;
        if let Some(animation) = self.animations.get_mut(&id) {
            let keep = animation.set_keyframe_base(target_visual.clone())
                || animation.transition_target() == Some(&target_visual);
            if keep {
                let current = animation.current();
                apply_visual_to_resolved(&mut resolved, parent_zoom, &current);
            } else if self.reduce_motion || !animatable {
                self.animations.remove(&id);
            } else {
                let from = animation.current();
                let next = VisualAnimation::new(from, target_visual, transition);
                if next.is_done() {
                    self.animations.remove(&id);
                } else {
                    apply_visual_to_resolved(&mut resolved, parent_zoom, &next.current());
                    self.animations
                        .insert(id, NodeAnimation::Transition(Box::new(next)));
                }
            }
        } else if animatable && !self.reduce_motion {
            let from = if entering {
                let node = self.document.node(id);
                node.starting_style().map(|_| {
                    let starting = node.resolve_starting_style(
                        &self.store,
                        &resolved.style,
                        self.color_scheme,
                    );
                    VisualStyle::of(&starting)
                })
            } else {
                None
            };
            let from = from.unwrap_or(current_visual.clone());
            if from != target_visual {
                let animation = VisualAnimation::new(from, target_visual, transition);
                if !animation.is_done() {
                    apply_visual_to_resolved(&mut resolved, parent_zoom, &animation.current());
                    self.animations
                        .insert(id, NodeAnimation::Transition(Box::new(animation)));
                }
            }
        }
        if self.discrete_pending.contains_key(&id) && !self.animations.contains_key(&id) {
            let target = self
                .discrete_pending
                .remove(&id)
                .expect("the pending discrete target exists");
            resolved.visible = target.visible;
            resolved.style.display = target.display;
            resolved.style.visibility = target.visibility;
        }
        let document_changed = old.document != resolved.document;
        let text_changed = old.text != resolved.text
            || old.spans != resolved.spans
            || old.style.text != resolved.style.text
            || document_changed;
        let validation_changed = old.validation_error != resolved.validation_error;
        let old_zoom = old.effective_zoom;
        let zoom = resolved.effective_zoom;
        let order_changed = old.style.order != resolved.style.order;
        let scene_changed = old != resolved;
        let text_value = resolved.text.clone().unwrap_or_default();
        let rich = resolved
            .spans
            .iter()
            .map(|span| {
                (
                    span.text.clone(),
                    text_format_with_patch(&resolved.style.text, &span.style),
                )
            })
            .collect::<Vec<_>>();
        let format = text_format(&resolved.style.text);
        let validation_event = validation_changed.then(|| UiEvent::ValidationChanged {
            node: id,
            valid: resolved.validation_error.is_none(),
            message: resolved.validation_error.clone(),
        });
        let overflow_changed = old.style.overflow != resolved.style.overflow;
        let is_scroll = resolved.style.overflow == Overflow::Scroll;
        self.resolved.insert(id, resolved);
        self.inherited_views.insert(id, inherited_expected);
        self.dependencies.replace(id, dependencies);
        if is_scroll {
            self.scroll_nodes.insert(id);
            if overflow_changed {
                self.pending_scrolls.insert(id);
            }
        } else {
            self.scroll_nodes.remove(&id);
            self.pending_scrolls.remove(&id);
            self.scrolls.remove(&id);
        }
        if is_text_input {
            self.editable_nodes.insert(id);
        }
        if is_list {
            self.list_nodes.insert(id);
            self.dirty_lists.insert(id);
        }
        if scene_changed {
            self.scene_painter.invalidate(id);
        }
        if is_text_input {
            if let Some(document) = self
                .resolved
                .get(&id)
                .and_then(|resolved| resolved.document.clone())
            {
                self.sync_rich_editor(id, &document, document_changed);
            } else {
                self.rich_editors.remove(&id);
                self.sync_editor(resources, id, &text_value, &rich, &format, text_changed);
            }
        }
        if let Some(event) = validation_event {
            self.events.push(event);
        }
        self.mark_containing_list(id);
        let mut layout_changed = self.layout.update_node(&self.resolved, id, text_changed);
        if order_changed {
            self.layout.resync_order(&self.document, id);
            layout_changed = true;
        }
        if (zoom - old_zoom).abs() > f32::EPSILON {
            self.rescale_descendants_zoom(id, zoom / old_zoom);
            layout_changed = true;
        }
        ChangeOutcome {
            layout_changed,
            scene_changed,
        }
    }

    fn parent_effective_zoom(&self, id: NodeId) -> f32 {
        self.document
            .node(id)
            .parent()
            .and_then(|parent| self.resolved.get(&parent))
            .map_or(1.0, |resolved| resolved.effective_zoom)
    }

    fn rescale_descendants_zoom(&mut self, root: NodeId, ratio: f32) {
        assert!(
            ratio.is_finite() && ratio > 0.0,
            "a zoom scale ratio is positive and finite"
        );
        self.zoom_layout_skip.insert(root);
        let descendants: Vec<NodeId> = self
            .document
            .subtree(root)
            .into_iter()
            .filter(|id| *id != root && self.resolved.contains_key(id))
            .collect();
        for id in descendants {
            let resolved = self
                .resolved
                .get_mut(&id)
                .expect("the descendant is resolved");
            resolved.style.scale_zoom(ratio);
            for span in &mut resolved.spans {
                span.style.scale_zoom(ratio);
            }
            resolved.effective_zoom *= ratio;
            self.scene_painter.invalidate(id);
            self.layout.update_node(&self.resolved, id, false);
            self.dirty_lists.extend(
                self.document
                    .subtree(id)
                    .into_iter()
                    .filter(|child| self.list_nodes.contains(child)),
            );
        }
        if self.list_nodes.contains(&root) {
            self.dirty_lists.insert(root);
        }
    }

    fn apply_state_change(&mut self, resources: &mut UiResources, candidates: &[Option<NodeId>]) {
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        for id in candidates.iter().flatten().copied() {
            if seen.insert(id) {
                ids.push(id);
            }
        }
        let mut layout_changed = false;
        let mut scene_changed = std::mem::take(&mut self.focus_ring_dirty);
        for id in ids {
            if !self.document.contains(id) {
                continue;
            }
            let outcome = self.recompute_node(resources, id);
            layout_changed |= outcome.layout_changed;
            scene_changed |= outcome.scene_changed;
        }
        if self.reconcile_layout(resources, layout_changed, scene_changed) {
            self.paint_scene(resources);
            self.generation += 1;
        }
        self.update_with(resources);
    }

    fn paint_scene(&mut self, resources: &mut UiResources) {
        self.sync_search_sessions();
        self.sync_focused_editor_scroll(resources, false);
        let search = self.search_highlights();
        let previous_names: HashSet<String> = self.scene.image_names().iter().cloned().collect();
        image_animation::sync_image_playback(
            &mut self.image_playback,
            self.reduce_motion,
            &resources.images,
            &previous_names,
        );
        let image_frames = self.image_frames();
        let Self {
            document,
            resolved,
            layout,
            editors,
            rich_editors,
            focused,
            focus_visible,
            scene,
            scene_painter,
            image_playback,
            reduce_motion,
            scale,
            viewport,
            diagnostic_markers,
            spell_issues,
            color_scheme,
            view_transition,
            ..
        } = self;
        let UiResources {
            text,
            atlas,
            images,
            image_atlas,
            ..
        } = resources;
        let fresh = scene_painter.paint(PaintInput {
            document,
            resolved,
            layout,
            editors,
            rich_editors,
            focused: *focused,
            focus_visible: *focus_visible,
            spell: spell_issues,
            search: &search,
            text,
            atlas,
            images,
            image_atlas,
            image_frames: &image_frames,
            color_scheme: *color_scheme,
            scale: *scale,
            viewport: *viewport,
        });
        *scene = if let Some(transition) = view_transition.as_ref() {
            Scene::crossfade(&transition.old_scene, &fresh, transition.progress)
        } else {
            fresh
        };
        if *diagnostic_markers {
            let mut markers = Vec::new();
            for id in document.preorder() {
                let resolved_node = resolved
                    .get(&id)
                    .unwrap_or_else(|| panic!("diagnostic node {id:?} is resolved"));
                if !resolved_node.is_shown() {
                    continue;
                }
                let node = document.node(id);
                let label = node
                    .name()
                    .map(str::to_string)
                    .or_else(|| resolved_node.label.clone());
                let Some(label) = label else {
                    continue;
                };
                let Some(rect) = layout.visual_bounds(id) else {
                    continue;
                };
                markers.push(spes_paint::SceneMarker {
                    label,
                    rect: *rect,
                    color: [0.25, 0.75, 1.0, 0.6],
                });
            }
            scene.set_markers(markers);
        } else {
            scene.set_markers(Vec::new());
        }
        image_animation::sync_image_playback(
            image_playback,
            *reduce_motion,
            images,
            scene.image_names(),
        );
        resources.enforce_image_budget();
        self.atlas_placement = resources.atlas.placement();
        self.image_placement = resources.image_atlas.placement();
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    pub fn window_title(&self) -> Option<String> {
        self.document
            .window()
            .title()
            .map(|template| template.resolve_scoped(&self.store, None))
    }

    pub fn window_metadata_revision(&self) -> (u64, u64, u64) {
        (
            self.store.revision(),
            self.image_revision,
            self.document.revision(),
        )
    }

    pub fn window_icon(&self) -> Option<spes_image::ImageData> {
        let name = self.document.window().icon()?;
        let handle = self.resources();
        let mut resources = handle
            .lock()
            .expect("ui resources are not borrowed recursively");
        resources.images.image_data(name)
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut Store {
        &mut self.store
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn define_image(&mut self, name: impl Into<String>, source: ImageSource) {
        self.with_resources(|ui, resources| {
            resources.define_image(name, source);
            ui.refresh_images(resources);
        });
    }

    pub fn load_image(&mut self, name: impl Into<String>, source: ImageSource) {
        self.define_image(name, source);
    }

    pub fn load_image_path(
        &mut self,
        name: impl Into<String>,
        path: impl Into<std::path::PathBuf>,
    ) {
        self.with_resources(|ui, resources| {
            resources.load_image_path(name, path);
            ui.refresh_images(resources);
        });
    }

    pub fn watch_image_path(
        &mut self,
        name: impl Into<String>,
        path: impl Into<std::path::PathBuf>,
    ) {
        self.with_resources(|ui, resources| {
            resources.watch_image_path(name, path);
            ui.refresh_images(resources);
        });
    }

    pub fn load_image_stream(
        &mut self,
        name: impl Into<String>,
        reader: Box<dyn std::io::Read + Send>,
        total: Option<u64>,
    ) {
        self.with_resources(|ui, resources| {
            resources.load_image_stream(name, reader, total);
            ui.refresh_images(resources);
        });
    }

    pub fn reload_image(&mut self, name: &str) -> bool {
        self.with_resources(|ui, resources| {
            if !resources.reload_image(name) {
                return false;
            }
            ui.refresh_images(resources);
            true
        })
    }

    pub fn remove_image(&mut self, name: &str) -> bool {
        self.with_resources(|ui, resources| {
            if !resources.remove_image(name) {
                return false;
            }
            ui.refresh_images(resources);
            true
        })
    }

    pub fn set_image_budget(&mut self, bytes: usize) {
        self.with_resources(|ui, resources| {
            resources.set_image_budget(bytes);
            ui.refresh_images(resources);
        });
    }

    pub fn image_state(&self, name: &str) -> Option<spes_image::ImageState> {
        self.lock_resources().image_state(name)
    }

    pub fn register_font(&mut self, data: impl AsRef<[u8]>) -> Vec<String> {
        self.with_resources(|ui, resources| {
            let families = resources.register_font(data);
            ui.update_with(resources);
            families
        })
    }

    pub fn register_font_as(&mut self, data: impl AsRef<[u8]>, family: &str) -> Vec<String> {
        self.with_resources(|ui, resources| {
            let families = resources.register_font_as(data, family);
            ui.update_with(resources);
            families
        })
    }

    pub fn register_font_path(&mut self, path: impl AsRef<std::path::Path>) -> Vec<String> {
        self.with_resources(|ui, resources| {
            let families = resources.register_font_path(path);
            ui.update_with(resources);
            families
        })
    }

    pub fn font_families(&mut self) -> Vec<String> {
        self.with_resources(|_, resources| resources.font_families())
    }

    fn refresh_images(&mut self, resources: &mut UiResources) {
        self.image_revision = resources.image_revision;
        self.scene_painter.invalidate_images();
        self.paint_scene(resources);
        self.generation += 1;
    }

    pub fn viewport(&self) -> Size {
        self.viewport
    }

    pub fn set_viewport(&mut self, viewport: Size) {
        assert!(
            viewport.width > 0.0 && viewport.height > 0.0,
            "the viewport has a non-zero area"
        );
        self.viewport = viewport;
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn set_scale(&mut self, scale: f32) {
        assert!(scale > 0.0, "the display scale is positive");
        self.scale = scale;
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn resolved(&self, id: NodeId) -> Option<&ResolvedNode> {
        self.resolved.get(&id)
    }

    pub fn valid(&self, id: NodeId) -> Option<bool> {
        self.resolved
            .get(&id)
            .map(|resolved| resolved.validation_error.is_none())
    }

    pub fn validation_error(&self, id: NodeId) -> Option<&str> {
        self.resolved
            .get(&id)
            .and_then(|resolved| resolved.validation_error.as_deref())
    }

    pub fn form_valid(&self, id: NodeId) -> bool {
        assert!(
            self.document.contains(id),
            "the form root {id:?} belongs to the document"
        );
        self.document.subtree(id).into_iter().all(|node| {
            self.resolved
                .get(&node)
                .is_none_or(|resolved| resolved.validation_error.is_none())
        })
    }

    pub fn machine_state(&self, name: &str) -> &str {
        let path = Path::parse(&format!("machines.{name}.state"));
        self.store.expect(&path).as_text()
    }

    pub fn rect(&self, id: NodeId) -> Option<&Rect> {
        self.layout.rect(id)
    }

    pub fn bounds(&self, id: NodeId) -> Option<&Rect> {
        self.layout.visual_bounds(id)
    }

    pub fn hit_test(&mut self, point: Point) -> Option<NodeId> {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            ui.hit_test_current(point)
        })
    }

    fn is_editable(&self, id: NodeId) -> bool {
        self.document.contains(id) && self.document.node(id).role().is_text_input()
    }

    fn is_multiline_node(&self, id: NodeId) -> bool {
        self.document.node(id).role() == Role::MultilineTextInput
    }

    fn is_editable_enabled(&self, id: NodeId) -> bool {
        if !self.is_editable(id) {
            return false;
        }
        self.resolved.get(&id).is_some_and(|resolved| {
            resolved.is_shown() && !resolved.disabled && !resolved.read_only
        })
    }

    fn is_focusable_node(&self, id: NodeId) -> bool {
        if !self.document.contains(id) {
            return false;
        }
        let Some(resolved) = self.resolved.get(&id) else {
            return false;
        };
        (self.document.node(id).focusable() || self.is_editable(id))
            && resolved.is_shown()
            && !resolved.disabled
    }

    fn visible_in_tree(&self, id: NodeId) -> bool {
        let target = self.resolved.get(&id);
        if !target.is_some_and(ResolvedNode::is_shown) {
            return false;
        }
        let mut current = self.document.node(id).parent();
        while let Some(candidate) = current {
            let Some(resolved) = self.resolved.get(&candidate) else {
                return false;
            };
            if !resolved.is_rendered() {
                return false;
            }
            current = self.document.node(candidate).parent();
        }
        true
    }

    fn modal_scope(&self) -> Option<NodeId> {
        spes_document::paint_order(&self.document, &self.resolved)
            .into_iter()
            .rev()
            .find(|id| {
                self.resolved.get(id).is_some_and(|resolved| resolved.modal)
                    && self.visible_in_tree(*id)
            })
    }

    fn is_within(&self, ancestor: NodeId, id: NodeId) -> bool {
        let mut current = Some(id);
        while let Some(candidate) = current {
            if candidate == ancestor {
                return true;
            }
            current = self.document.node(candidate).parent();
        }
        false
    }

    fn first_focusable_in_scope(&self, scope: NodeId) -> Option<NodeId> {
        let mut first = None;
        for id in self.document.preorder() {
            if !self.is_within(scope, id) || !self.is_focusable_node(id) {
                continue;
            }
            if self.document.node(id).autofocus() {
                return Some(id);
            }
            if first.is_none() {
                first = Some(id);
            }
        }
        first
    }

    fn sync_autofocus(&mut self, resources: &mut UiResources) -> bool {
        if let Some(focused) = self.focused {
            if self.document.contains(focused) && self.document.node(focused).autofocus() {
                self.autofocus_consumed.insert(focused);
            }
            return false;
        }
        let target = self.document.preorder().into_iter().find(|id| {
            self.is_focusable_node(*id)
                && self.in_focus_scope(*id)
                && self.document.node(*id).autofocus()
                && !self.autofocus_consumed.contains(id)
        });
        let Some(target) = target else {
            return false;
        };
        self.autofocus_consumed.insert(target);
        let old = self.focused;
        self.cancel_preedit_for(old);
        self.finish_edit_session();
        self.focused = Some(target);
        self.focus_visible = true;
        self.focus_ring_dirty = true;
        self.events.push(UiEvent::FocusChanged(Some(target)));
        self.remember_roving_focus(target);
        self.sync_temporal_focus(Some(target));
        self.apply_state_change(resources, &[old, Some(target)]);
        true
    }

    fn roving_container(&self, id: NodeId) -> Option<NodeId> {
        let node = self.document.node(id);
        let role = node.role();
        match role {
            Role::Radio => {
                let mut current = node.parent();
                while let Some(candidate) = current {
                    let candidate_role = self.document.node(candidate).role();
                    if candidate_role == Role::RadioGroup {
                        return Some(candidate);
                    }
                    current = self.document.node(candidate).parent();
                }
                node.parent().filter(|parent| {
                    self.document.node(*parent).children().iter().any(|child| {
                        *child != id && self.document.node(*child).role() == Role::Radio
                    })
                })
            }
            Role::Tab => node
                .parent()
                .filter(|parent| self.document.node(*parent).role() == Role::TabList),
            Role::ListItem => node
                .parent()
                .filter(|parent| self.document.node(*parent).role() == Role::List),
            Role::TreeItem => {
                let mut current = node.parent();
                while let Some(candidate) = current {
                    let candidate_role = self.document.node(candidate).role();
                    if candidate_role == Role::Tree {
                        return Some(candidate);
                    }
                    current = self.document.node(candidate).parent();
                }
                None
            }
            Role::Cell | Role::ColumnHeader | Role::RowHeader => {
                let mut current = node.parent();
                while let Some(candidate) = current {
                    if self.document.node(candidate).role() == Role::Table {
                        return Some(candidate);
                    }
                    current = self.document.node(candidate).parent();
                }
                None
            }
            _ => None,
        }
    }

    fn roving_members(&self, container: NodeId) -> Vec<NodeId> {
        let node = self.document.node(container);
        let container_role = node.role();
        let member = |id: &NodeId| match container_role {
            Role::RadioGroup => self.document.node(*id).role() == Role::Radio,
            Role::TabList => self.document.node(*id).role() == Role::Tab,
            Role::List => self.document.node(*id).role() == Role::ListItem,
            Role::Tree => self.document.node(*id).role() == Role::TreeItem,
            Role::Table => matches!(
                self.document.node(*id).role(),
                Role::Cell | Role::ColumnHeader | Role::RowHeader
            ),
            _ => self.document.node(*id).role() == Role::Radio,
        };
        let container_is_composite = matches!(
            container_role,
            Role::RadioGroup | Role::TabList | Role::List | Role::Tree | Role::Table
        );
        if container_is_composite {
            self.document
                .subtree(container)
                .into_iter()
                .filter(|id| *id != container && member(id))
                .filter(|id| self.is_focusable_node(*id) && self.in_focus_scope(*id))
                .collect()
        } else {
            node.children()
                .iter()
                .copied()
                .filter(|id| member(id))
                .filter(|id| self.is_focusable_node(*id) && self.in_focus_scope(*id))
                .collect()
        }
    }

    fn is_roving_stop(&self, id: NodeId) -> bool {
        if self.document.node(id).tab_index().is_some() {
            return true;
        }
        let Some(container) = self.roving_container(id) else {
            return true;
        };
        let members = self.roving_members(container);
        if members.is_empty() {
            return true;
        }
        if let Some(focused) = self.focused
            && members.contains(&focused)
        {
            return focused == id;
        }
        if let Some(last) = self.roving_focus.get(&container)
            && members.contains(last)
        {
            return *last == id;
        }
        let selected = members.iter().copied().find(|member| {
            self.resolved.get(member).is_some_and(|resolved| {
                resolved.checked == Some(true) || resolved.selected == Some(true)
            })
        });
        selected.unwrap_or(members[0]) == id
    }

    fn remember_roving_focus(&mut self, id: NodeId) {
        if let Some(container) = self.roving_container(id) {
            self.roving_focus.insert(container, id);
        }
    }

    fn sync_modal_focus(&mut self, resources: &mut UiResources) -> bool {
        let top = self.modal_scope();
        let previous_active = self.active_modal;
        let mut restored = None;
        while let Some((modal, saved)) = self.modal_focus.last().copied() {
            let keep = top.is_some_and(|scope| self.is_within(scope, modal));
            if keep {
                break;
            }
            self.modal_focus.pop();
            restored = Some(saved);
        }
        let mut target = self.focused;
        if let Some(saved) = restored {
            target = saved.filter(|id| {
                self.is_focusable_node(*id) && top.is_none_or(|scope| self.is_within(scope, *id))
            });
        }
        if let Some(scope) = top
            && self.modal_focus.last().map(|(modal, _)| *modal) != Some(scope)
        {
            self.modal_focus.push((scope, target));
            target = self.first_focusable_in_scope(scope);
        }
        if let Some(scope) = top
            && target.is_none_or(|id| !self.is_focusable_node(id) || !self.is_within(scope, id))
        {
            target = self.first_focusable_in_scope(scope);
        }
        target = target.filter(|id| {
            self.is_focusable_node(*id) && top.is_none_or(|scope| self.is_within(scope, *id))
        });
        self.active_modal = top;
        if target == self.focused
            && (target.is_none() || self.focus_visible || previous_active == top)
        {
            return false;
        }
        let old = self.focused;
        self.cancel_preedit_for(old);
        self.finish_edit_session();
        self.focused = target;
        self.focus_visible = target.is_some();
        if let Some(target) = target {
            self.remember_roving_focus(target);
        }
        if self.focused != old {
            self.events.push(UiEvent::FocusChanged(target));
        }
        self.sync_temporal_focus(target);
        self.focus_ring_dirty = true;
        self.apply_state_change(resources, &[old, target]);
        true
    }

    fn in_focus_scope(&self, id: NodeId) -> bool {
        self.modal_scope()
            .is_none_or(|modal| self.is_within(modal, id))
    }

    fn in_pointer_scope(&self, id: NodeId) -> bool {
        self.modal_scope()
            .is_none_or(|modal| self.is_within(modal, id) || self.overlay_contains(id))
    }

    fn is_modal_background(&self, id: NodeId) -> bool {
        self.modal_scope().is_some_and(|modal| {
            !self.is_within(modal, id) && !self.is_within(id, modal) && !self.overlay_contains(id)
        })
    }

    fn is_actionable_node(&self, id: NodeId) -> bool {
        let Some(resolved) = self.resolved.get(&id) else {
            return false;
        };
        if !resolved.is_shown() || resolved.disabled {
            return false;
        }
        let node = self.document.node(id);
        let role = node.role();
        resolved.style.pointer
            || self.is_editable(id)
            || role.is_selectable()
            || role.is_toggle()
            || role.is_header()
            || role.is_select()
            || role.is_temporal_input()
            || role.is_link() && resolved.href.is_some()
            || role == spes_document::Role::Option
            || (role == spes_document::Role::TreeItem && resolved.expanded.is_some())
    }

    fn hit_test_current(&self, point: Point) -> Option<NodeId> {
        for id in spes_document::paint_order(&self.document, &self.resolved)
            .into_iter()
            .rev()
        {
            if !self.in_pointer_scope(id) {
                continue;
            }
            let Some(resolved) = self.resolved.get(&id) else {
                continue;
            };
            let role = self.document.node(id).role();
            if !resolved.style.pointer
                && !self.is_editable(id)
                && !role.is_toggle()
                && !role.is_select()
                && !role.is_temporal_input()
                && !(role.is_link() && resolved.href.is_some())
            {
                continue;
            }
            if !resolved.is_shown()
                || resolved.disabled
                || resolved.style.pointer_events == PointerEvents::None
            {
                continue;
            }
            let Some(rect) = self.layout.rect(id) else {
                continue;
            };
            let local = self.layout.transform(id).inverse().apply(point);
            if !resolved.style.contains_shape(*rect, local)
                || !resolved.style.contains_clip_path(*rect, local)
            {
                continue;
            }
            if self.clipped_by_ancestor(id, point) {
                continue;
            }
            return Some(id);
        }
        None
    }

    fn clipped_by_ancestor(&self, id: NodeId, point: Point) -> bool {
        if self
            .resolved
            .get(&id)
            .is_some_and(|resolved| resolved.style.position == spes_document::Position::Fixed)
        {
            return false;
        }
        let mut current = self.document.node(id).parent();
        while let Some(ancestor) = current {
            let node = self.document.node(ancestor);
            let resolved = self
                .resolved
                .get(&ancestor)
                .unwrap_or_else(|| panic!("ancestor {ancestor:?} is resolved"));
            if !resolved.visible || resolved.style.display == Display::None {
                return true;
            }
            if matches!(resolved.style.overflow, Overflow::Hidden | Overflow::Scroll)
                || resolved.style.clip_path.is_some()
            {
                let rect = self
                    .layout
                    .rect(ancestor)
                    .expect("every document node has a layout rect");
                let local = self.layout.transform(ancestor).inverse().apply(point);
                if !resolved.style.contains_clip_path(*rect, local) {
                    return true;
                }
                if matches!(resolved.style.overflow, Overflow::Hidden | Overflow::Scroll)
                    && !rect
                        .inset(resolved.style.border_width)
                        .rounded_contains_with(
                            local,
                            resolved.style.clip_radius(),
                            resolved.style.corner_shape,
                        )
                {
                    return true;
                }
            }
            if resolved.style.position == spes_document::Position::Fixed {
                return false;
            }
            current = node.parent();
        }
        false
    }

    fn text_input_geometry(&self, id: NodeId) -> Option<(Point, f32)> {
        let resolved = self.resolved.get(&id)?;
        let rect = *self.layout.rect(id)?;
        let style = &resolved.style;
        let origin = Point::new(
            rect.origin.x + style.border_width.left + style.padding.left,
            rect.origin.y + style.border_width.top + style.padding.top,
        );
        let width =
            (rect.size.width - style.border_width.horizontal() - style.padding.horizontal())
                .max(1.0);
        Some((origin, width))
    }

    fn editor_click(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        point: Point,
        click_count: u8,
    ) {
        if self.is_rich_node(id) {
            self.rich_editor_click(resources, id, point, click_count);
            return;
        }
        let local = self.layout.transform(id).inverse().apply(point);
        self.cancel_preedit_for(Some(id));
        let Some((hit, width)) = self.editor_viewport_clamped_y(id, local) else {
            return;
        };
        if let Some(editor) = self.editors.get_mut(&id) {
            match click_count {
                2 => editor.select_word_at(&mut resources.text, hit.x, hit.y, width),
                3 => editor.select_line_at(&mut resources.text, hit.x, hit.y, width),
                _ => editor.click(&mut resources.text, hit.x, hit.y, width),
            }
        }
        self.refresh_editor_scene(resources);
    }

    fn next_click_count(&mut self, hit: Option<NodeId>, position: Point) -> u8 {
        let Some(node) = hit else {
            self.last_click = None;
            return 1;
        };
        if !self.is_editable(node) && !self.tree_nodes.contains_key(&node) {
            self.last_click = None;
            return 1;
        }
        let now = Instant::now();
        let count = match self.last_click {
            Some(record)
                if record.node == node
                    && now.duration_since(record.time) <= Duration::from_millis(500)
                    && {
                        let dx = record.position.x - position.x;
                        let dy = record.position.y - position.y;
                        dx * dx + dy * dy <= 16.0
                    } =>
            {
                if record.count >= 3 {
                    1
                } else {
                    record.count + 1
                }
            }
            _ => 1,
        };
        self.last_click = Some(ClickRecord {
            node,
            position,
            time: now,
            count,
        });
        count
    }

    fn editor_drag(&mut self, resources: &mut UiResources, id: NodeId, point: Point) {
        if self.is_rich_node(id) {
            self.rich_editor_drag(resources, id, point);
            return;
        }
        let local = self.layout.transform(id).inverse().apply(point);
        self.cancel_preedit_for(Some(id));
        let Some((hit, width)) = self.editor_viewport_clamped_y(id, local) else {
            return;
        };
        if let Some(editor) = self.editors.get_mut(&id) {
            editor.drag(&mut resources.text, hit.x, hit.y, width);
        }
        self.refresh_editor_scene(resources);
    }

    fn refresh_editor_scene(&mut self, resources: &mut UiResources) {
        self.sync_focused_editor_scroll(resources, true);
        self.paint_scene(resources);
        self.generation += 1;
    }

    fn cancel_preedit_for(&mut self, id: Option<NodeId>) -> bool {
        let Some(id) = id else {
            return false;
        };
        let cancelled = if let Some(editor) = self.rich_editors.get_mut(&id) {
            editor.cancel_preedit()
        } else {
            self.editors
                .get_mut(&id)
                .is_some_and(|editor| editor.cancel_preedit())
        };
        if cancelled {
            self.ime_preedit = None;
        }
        cancelled
    }

    fn commit_editor(&mut self, resources: &mut UiResources, id: NodeId) {
        self.commit_editor_with(resources, id, true);
    }

    fn commit_editor_isolated(&mut self, resources: &mut UiResources, id: NodeId) {
        self.commit_editor_with(resources, id, false);
    }

    fn commit_editor_with(&mut self, resources: &mut UiResources, id: NodeId, coalesce: bool) {
        let Some((content, runs)) = self
            .editors
            .get(&id)
            .map(|editor| (editor.content().to_string(), editor.run_patches()))
        else {
            return;
        };
        let mut spans = Vec::new();
        for (range, patch) in runs {
            if range.start >= range.end {
                continue;
            }
            let document_patch = text_style_patch_from_text(&patch);
            let properties = spes_document::text_style_patch_to_properties(&document_patch);
            if properties.is_empty() {
                continue;
            }
            let start = content[..range.start].chars().count();
            let end = content[..range.end].chars().count();
            spans.push(RichTextSpan::new(start, end, properties));
        }
        let rich = RichText::new(content.clone(), spans);
        let node = self.document.node(id);
        let binding = node
            .text()
            .and_then(|template| template.single_binding())
            .expect("a text input binds a single data path");
        let path = resolve_path(binding, node.scope());
        if coalesce {
            let key = self.edit_history_key(id);
            self.store.begin_coalesced_transaction("Edit text", key);
        } else {
            self.finish_edit_session();
            self.store.begin_transaction("Edit text");
        }
        let changed = self.store.set_exact(&path, Value::RichText(rich));
        self.store.commit_transaction();
        if changed {
            self.events.push(UiEvent::TextChanged {
                node: id,
                text: content,
            });
        }
        self.update_with(resources);
        if changed {
            self.invoke_change_action_with(resources, id);
        }
        self.refresh_editor_scene(resources);
    }

    fn finish_edit(&mut self, resources: &mut UiResources, id: NodeId, changed: bool) {
        if changed {
            self.commit_editor(resources, id);
        } else {
            self.refresh_editor_scene(resources);
        }
    }

    pub fn pointer_move(&mut self, point: Point) -> Option<NodeId> {
        self.with_resources(|ui, resources| {
            ui.pointer_event_with(resources, PointerEvent::mouse(PointerPhase::Moved, point))
                .target
        })
    }

    pub fn pointer_leave(&mut self) {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            if let Some(old) = ui.pointer_leave_state(PointerId::Mouse) {
                ui.apply_state_change(resources, &[Some(old)]);
            }
        });
    }

    pub fn window_blur(&mut self) {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            ui.cancel_reorder_with(resources);
            let mut nodes = Vec::new();
            ui.clear_pointer_state(&mut nodes);
            nodes.push(ui.key_pressed.take());
            ui.apply_state_change(resources, &nodes);
            if ui.touch_selection.is_some() || ui.selection_handles.is_some() {
                ui.touch_selection = None;
                let removed = ui.remove_selection_handles();
                if removed {
                    ui.update_with(resources);
                }
            }
            ui.touch_selection_hold = None;
            if ui.select_overlay.is_some() {
                ui.close_select_with(resources);
            }
            if ui.date_overlay.is_some() {
                ui.close_date_with(resources);
            }
        });
    }

    fn hit_node_any(&self, point: Point) -> Option<NodeId> {
        for id in spes_document::paint_order(&self.document, &self.resolved)
            .into_iter()
            .rev()
        {
            if !self.in_pointer_scope(id) {
                continue;
            }
            let Some(resolved) = self.resolved.get(&id) else {
                continue;
            };
            if !resolved.is_shown()
                || resolved.disabled
                || resolved.style.pointer_events == PointerEvents::None
            {
                continue;
            }
            let Some(rect) = self.layout.rect(id) else {
                continue;
            };
            let local = self.layout.transform(id).inverse().apply(point);
            if !resolved.style.contains_shape(*rect, local)
                || !resolved.style.contains_clip_path(*rect, local)
            {
                continue;
            }
            if self.clipped_by_ancestor(id, point) {
                continue;
            }
            return Some(id);
        }
        None
    }

    pub fn window_action_at(&mut self, point: Point) -> WindowAction {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let Some(hit) = ui.hit_node_any(point) else {
                return WindowAction::None;
            };
            let mut current = Some(hit);
            while let Some(candidate) = current {
                let node = ui.document.node(candidate);
                let action = node.window_action();
                match action {
                    WindowAction::NoDrag => return WindowAction::None,
                    WindowAction::None => {}
                    other => return other,
                }
                let resolved = ui
                    .resolved
                    .get(&candidate)
                    .unwrap_or_else(|| panic!("window hit node {candidate:?} is resolved"));
                if resolved.style.pointer
                    || node.on_click().is_some()
                    || node.focusable()
                    || node.role().is_text_input()
                    || node.role().is_temporal_input()
                {
                    return WindowAction::None;
                }
                current = node.parent();
            }
            WindowAction::None
        })
    }

    pub fn cursor_at(&mut self, point: Point) -> CursorStyle {
        self.cursor_request_at(point).icon_style()
    }

    pub fn drag_target(&self) -> Option<NodeId> {
        self.drag_target
    }

    fn drop_target_current(&self, point: Point) -> Option<NodeId> {
        let hit = self.hit_node_any(point)?;
        let mut current = Some(hit);
        while let Some(candidate) = current {
            let node = self.document.node(candidate);
            let resolved = self
                .resolved
                .get(&candidate)
                .unwrap_or_else(|| panic!("drop hit node {candidate:?} is resolved"));
            if !resolved.is_shown() {
                return None;
            }
            if node.drop_target() && !resolved.disabled {
                return Some(candidate);
            }
            current = node.parent();
        }
        None
    }

    fn editable_target_current(&self, point: Point) -> Option<NodeId> {
        let hit = self.hit_node_any(point)?;
        let mut current = Some(hit);
        while let Some(candidate) = current {
            let node = self.document.node(candidate);
            let resolved = self
                .resolved
                .get(&candidate)
                .unwrap_or_else(|| panic!("drop hit node {candidate:?} is resolved"));
            if !resolved.is_shown() {
                return None;
            }
            if node.role().is_text_input() && self.is_editable_enabled(candidate) {
                return Some(candidate);
            }
            current = node.parent();
        }
        None
    }

    pub fn drag_hover(
        &mut self,
        point: Point,
        data: &TransferData,
        allowed: DropEffect,
    ) -> DropEffect {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let drop_target = ui.drop_target_current(point);
            let editable = if drop_target.is_none() {
                ui.editable_target_current(point)
            } else {
                None
            };
            let accepted = data.validate().is_ok()
                && (drop_target.is_some() || editable.is_some() && data.paste_text().is_ok());
            let target = if accepted {
                drop_target.or(editable)
            } else {
                None
            };
            let effect = if accepted {
                allowed.preferred()
            } else {
                DropEffect::NONE
            };
            let previous = ui.drag_target;
            let next = target.filter(|_| !effect.is_none());
            ui.drag_target = next;
            if previous != next {
                ui.apply_state_change(resources, &[previous, next]);
            }
            ui.events.push(UiEvent::DragOver { target, effect });
            if ui.tooltip.is_some() {
                ui.update_with(resources);
            }
            effect
        })
    }

    pub fn drag_leave(&mut self) {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let previous = ui.drag_target.take();
            if previous.is_some() {
                ui.apply_state_change(resources, &[previous]);
            }
            ui.events.push(UiEvent::DragLeave);
            if ui.tooltip.is_some() {
                ui.update_with(resources);
            }
        });
    }

    pub fn drag_source_at(&mut self, point: Point) -> Option<(NodeId, TransferData)> {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let hit = ui.hit_node_any(point)?;
            let mut current = Some(hit);
            while let Some(candidate) = current {
                let node = ui.document.node(candidate);
                let resolved = ui
                    .resolved
                    .get(&candidate)
                    .unwrap_or_else(|| panic!("drag source node {candidate:?} is resolved"));
                if !resolved.is_shown() || resolved.disabled {
                    return None;
                }
                if let Some(spec) = node.drag_source() {
                    let scope = node.scope();
                    let text = spec
                        .text()
                        .map(|template| template.resolve_scoped(&ui.store, scope))
                        .filter(|value| !value.is_empty());
                    let html = spec
                        .html()
                        .map(|template| template.resolve_scoped(&ui.store, scope))
                        .filter(|value| !value.is_empty());
                    let markdown = spec
                        .markdown()
                        .map(|template| template.resolve_scoped(&ui.store, scope))
                        .filter(|value| !value.is_empty());
                    let rtf = spec
                        .rtf()
                        .map(|template| template.resolve_scoped(&ui.store, scope))
                        .filter(|value| !value.is_empty());
                    let image = spec.image().and_then(|template| {
                        let name = template.resolve_scoped(&ui.store, scope);
                        if name.is_empty() {
                            return None;
                        }
                        assert!(
                            resources.images.contains(&name),
                            "drag source image {name:?} is a registered image resource"
                        );
                        if let Some(intrinsic) = resources.images.intrinsic(&name) {
                            assert!(
                                !intrinsic.vector,
                                "drag source image {name:?} is a raster image resource"
                            );
                        }
                        let data = resources.images.image_data(&name)?;
                        Some(TransferImage::from_rgba(
                            data.width(),
                            data.height(),
                            data.pixels().to_vec(),
                        ))
                    });
                    let files = match spec.files() {
                        None => Vec::new(),
                        Some(binding) => match binding.resolve_scoped(&ui.store, scope).as_ref() {
                            Value::Text(path) => vec![PathBuf::from(path)],
                            Value::List(items) => items
                                .iter()
                                .map(|item| PathBuf::from(item.as_text()))
                                .collect(),
                            other => panic!(
                                "a drag source files binding resolves to text or a list, found {other:?}"
                            ),
                        },
                    };
                    let data =
                        TransferData::from_parts(text, html, markdown, rtf, files, image)?;
                    if data.validate().is_err() {
                        return None;
                    }
                    return Some((candidate, data));
                }
                current = node.parent();
            }
            None
        })
    }

    pub fn drop_data(
        &mut self,
        point: Point,
        data: TransferData,
        allowed: DropEffect,
    ) -> DropEffect {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let drop_target = ui.drop_target_current(point);
            let editable = if drop_target.is_none() {
                ui.editable_target_current(point)
            } else {
                None
            };
            let accepted = data.validate().is_ok()
                && (drop_target.is_some() || editable.is_some() && data.paste_text().is_ok());
            let target = if accepted {
                drop_target.or(editable)
            } else {
                None
            };
            let effect = if accepted {
                allowed.preferred()
            } else {
                DropEffect::NONE
            };
            let previous = ui.drag_target.take();
            if previous.is_some() {
                ui.apply_state_change(resources, &[previous]);
            }
            let action = if !effect.is_none() && drop_target.is_some() {
                let mut current = target;
                let mut action = None;
                while let Some(candidate) = current {
                    if let Some(name) = ui.document.node(candidate).on_drop() {
                        action = Some(name.to_string());
                        break;
                    }
                    current = ui.document.node(candidate).parent();
                }
                action
            } else {
                None
            };
            if !effect.is_none()
                && let Some(editable) = editable
            {
                ui.drop_into_editable_with(resources, editable, point, &data);
            }
            ui.events.push(UiEvent::Drop {
                target,
                data,
                effect,
            });
            if let (Some(name), Some(target)) = (action, drop_target) {
                ui.invoke_action_with(resources, &name, Some(target));
            }
            effect
        })
    }

    fn drop_into_editable_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        point: Point,
        data: &TransferData,
    ) -> bool {
        if !self.document.contains(id) || !self.is_editable_enabled(id) {
            return false;
        }
        let Ok(plain) = data.paste_text() else {
            return false;
        };
        if self.focused != Some(id) {
            self.set_focus_with(resources, Some(id));
        }
        self.update_with(resources);
        self.editor_click(resources, id, point, 1);
        self.paste_transfer_into_with(resources, id, data, &plain)
    }

    fn focus_target(&self, id: NodeId) -> Option<NodeId> {
        let mut current = Some(id);
        while let Some(candidate) = current {
            if self.is_focusable_node(candidate) && self.in_focus_scope(candidate) {
                return Some(candidate);
            }
            current = self.document.node(candidate).parent();
        }
        None
    }

    pub fn pointer_down(&mut self, point: Point) -> Option<NodeId> {
        self.with_resources(|ui, resources| {
            ui.pointer_event_with(resources, PointerEvent::mouse(PointerPhase::Started, point))
                .target
        })
    }

    pub fn pointer_up(&mut self, point: Point) -> Option<UiEvent> {
        self.with_resources(|ui, resources| {
            ui.pointer_event_with(resources, PointerEvent::mouse(PointerPhase::Ended, point))
                .events
                .into_iter()
                .find(|event| matches!(event, UiEvent::Click(_)))
        })
    }

    pub fn hovered(&self) -> Option<NodeId> {
        self.mouse_hovered()
    }

    pub fn pressed(&self) -> Option<NodeId> {
        self.mouse_pressed()
    }

    pub fn focused(&self) -> Option<NodeId> {
        self.focused
    }

    pub fn focus_visible(&self) -> bool {
        self.focus_visible
    }

    pub fn set_focus(&mut self, focus: Option<NodeId>) {
        self.with_resources(|ui, resources| ui.set_focus_with(resources, focus));
    }

    fn set_focus_with(&mut self, resources: &mut UiResources, focus: Option<NodeId>) {
        self.update_with(resources);
        if let Some(id) = focus {
            assert!(
                self.is_focusable_node(id) && self.in_focus_scope(id),
                "only a visible enabled focusable node in the active focus scope receives focus"
            );
        }
        if self.focused != focus
            && (self.touch_selection.is_some() || self.selection_handles.is_some())
        {
            self.clear_touch_selection(resources);
        }
        if self
            .table_edit
            .as_ref()
            .is_some_and(|edit| Some(edit.editor) != focus)
        {
            self.close_table_edit();
        }
        let next_visible = focus.is_some();
        if self.focused != focus || self.focus_visible != next_visible {
            let old = self.focused;
            self.cancel_preedit_for(old);
            self.finish_edit_session();
            self.focused = focus;
            if let Some(focus) = focus
                && self.is_editable(focus)
            {
                self.last_editable = Some(focus);
            }
            if let Some(focus) = focus {
                self.remember_roving_focus(focus);
            }
            self.sync_temporal_focus(focus);
            self.focus_visible = next_visible;
            self.focus_ring_dirty = true;
            self.apply_state_change(resources, &[old, focus]);
            self.refresh_editor_scene(resources);
        }
    }

    fn focus_order(&self) -> Vec<NodeId> {
        let mut positive: Vec<(i32, usize, NodeId)> = Vec::new();
        let mut natural = Vec::new();
        for (order, id) in self.document.preorder().into_iter().enumerate() {
            if !self.is_focusable_node(id) || !self.in_focus_scope(id) {
                continue;
            }
            match self.document.node(id).tab_index() {
                Some(index) if index < 0 => continue,
                Some(index) if index > 0 => {
                    if self.is_roving_stop(id) {
                        positive.push((index, order, id));
                    }
                }
                _ => {
                    if self.is_roving_stop(id) {
                        natural.push(id);
                    }
                }
            }
        }
        positive.sort_by_key(|(index, order, _)| (*index, *order));
        positive
            .into_iter()
            .map(|(_, _, id)| id)
            .chain(natural)
            .collect()
    }

    fn move_focus(&mut self, resources: &mut UiResources, reverse: bool) -> Option<NodeId> {
        let order = self.focus_order();
        if order.is_empty() {
            let old = self.focused.take();
            if old.is_some() {
                self.cancel_preedit_for(old);
                self.focus_visible = false;
                self.focus_ring_dirty = true;
                self.apply_state_change(resources, &[old]);
                self.refresh_editor_scene(resources);
            }
            return None;
        }
        let next = match self
            .focused
            .and_then(|id| order.iter().position(|candidate| *candidate == id))
        {
            Some(index) if reverse => order[(index + order.len() - 1) % order.len()],
            Some(index) => order[(index + 1) % order.len()],
            None if reverse => order[order.len() - 1],
            None => order[0],
        };
        if self.focused != Some(next) || !self.focus_visible {
            let old = self.focused;
            self.cancel_preedit_for(old);
            self.finish_edit_session();
            self.focused = Some(next);
            self.remember_roving_focus(next);
            self.sync_temporal_focus(Some(next));
            self.focus_visible = true;
            self.focus_ring_dirty = true;
            self.apply_state_change(resources, &[old, Some(next)]);
            self.scroll_into_view(resources, next);
            self.refresh_editor_scene(resources);
        }
        Some(next)
    }

    fn move_focus_direction(
        &mut self,
        resources: &mut UiResources,
        key: NamedKey,
    ) -> Option<NodeId> {
        let current = self.focused?;
        let current_rect = *self.layout.visual_bounds(current)?;
        let current_center = Point::new(
            current_rect.origin.x + current_rect.size.width * 0.5,
            current_rect.origin.y + current_rect.size.height * 0.5,
        );
        let mut best: Option<(f32, NodeId)> = None;
        for candidate in self.document.preorder() {
            if candidate == current
                || !self.is_focusable_node(candidate)
                || !self.in_focus_scope(candidate)
            {
                continue;
            }
            let Some(rect) = self.layout.visual_bounds(candidate) else {
                continue;
            };
            let center = Point::new(
                rect.origin.x + rect.size.width * 0.5,
                rect.origin.y + rect.size.height * 0.5,
            );
            let (primary, secondary) = match key {
                NamedKey::ArrowRight => {
                    let delta = center.x - current_center.x;
                    if delta <= 1.0 {
                        continue;
                    }
                    (delta, (center.y - current_center.y).abs())
                }
                NamedKey::ArrowLeft => {
                    let delta = current_center.x - center.x;
                    if delta <= 1.0 {
                        continue;
                    }
                    (delta, (center.y - current_center.y).abs())
                }
                NamedKey::ArrowDown => {
                    let delta = center.y - current_center.y;
                    if delta <= 1.0 {
                        continue;
                    }
                    (delta, (center.x - current_center.x).abs())
                }
                NamedKey::ArrowUp => {
                    let delta = current_center.y - center.y;
                    if delta <= 1.0 {
                        continue;
                    }
                    (delta, (center.x - current_center.x).abs())
                }
                _ => continue,
            };
            let score = primary + secondary * 2.0;
            if best.is_none_or(|(best_score, _)| score < best_score) {
                best = Some((score, candidate));
            }
        }
        let (_, next) = best?;
        let old = self.focused;
        self.cancel_preedit_for(old);
        self.finish_edit_session();
        self.focused = Some(next);
        self.remember_roving_focus(next);
        self.sync_temporal_focus(Some(next));
        self.focus_visible = true;
        self.focus_ring_dirty = true;
        self.apply_state_change(resources, &[old, Some(next)]);
        self.scroll_into_view(resources, next);
        self.refresh_editor_scene(resources);
        Some(next)
    }

    pub fn copy_selection(&self) -> Option<String> {
        let id = self.focused?;
        if self.document.node(id).role().is_password() {
            return None;
        }
        if let Some(text) = self.table_copy_selection() {
            return Some(text);
        }
        self.rich_copy_selection().or_else(|| {
            self.editors
                .get(&id)
                .and_then(|editor| editor.copy_selection())
        })
    }

    pub fn cut_selection(&mut self) -> Option<String> {
        self.with_resources(|ui, resources| ui.cut_selection_with(resources))
    }

    pub(crate) fn cut_selection_with(&mut self, resources: &mut UiResources) -> Option<String> {
        self.update_with(resources);
        let id = self.focused?;
        if self.table_cell_focus(id).is_some() {
            return self.table_cut_selection_with(resources);
        }
        if !self.is_editable_enabled(id) || self.document.node(id).role().is_password() {
            return None;
        }
        if self.is_rich_node(id) {
            return self.rich_cut_selection_with(resources, id);
        }
        self.cancel_preedit_for(Some(id));
        self.finish_edit_session();
        let text = self.editors.get_mut(&id)?.cut_selection()?;
        self.commit_editor_isolated(resources, id);
        Some(text)
    }

    fn edit_history_key(&mut self, id: NodeId) -> String {
        if self.edit_session != Some(id) {
            self.edit_session = Some(id);
            self.edit_session_serial += 1;
        }
        format!("edit:{}:{}", id.as_u64(), self.edit_session_serial)
    }

    fn finish_edit_session(&mut self) {
        self.edit_session = None;
    }

    pub fn undo(&mut self) -> bool {
        self.with_resources(|ui, resources| ui.undo_with(resources))
    }

    fn undo_with(&mut self, resources: &mut UiResources) -> bool {
        self.update_with(resources);
        self.finish_edit_session();
        if let Some(id) = self.focused.filter(|id| self.is_editable_enabled(*id))
            && self.cancel_preedit_for(Some(id))
        {
            self.refresh_editor_scene(resources);
            return false;
        }
        self.history_undo_with(resources)
    }

    fn history_undo_with(&mut self, resources: &mut UiResources) -> bool {
        let Some(label) = self.store.undo() else {
            return false;
        };
        self.events.push(UiEvent::Undo { label });
        self.update_with(resources);
        true
    }

    fn history_redo_with(&mut self, resources: &mut UiResources) -> bool {
        let Some(label) = self.store.redo() else {
            return false;
        };
        self.events.push(UiEvent::Redo { label });
        self.update_with(resources);
        true
    }

    pub fn can_undo(&self) -> bool {
        self.store.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.store.can_redo()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.store.undo_label()
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.store.redo_label()
    }

    pub fn clear_history(&mut self) {
        self.edit_session = None;
        self.store.clear_history();
    }

    pub fn redo(&mut self) -> bool {
        self.with_resources(|ui, resources| ui.redo_with(resources))
    }

    fn redo_with(&mut self, resources: &mut UiResources) -> bool {
        self.update_with(resources);
        self.finish_edit_session();
        if let Some(id) = self.focused.filter(|id| self.is_editable_enabled(*id))
            && self.cancel_preedit_for(Some(id))
        {
            self.refresh_editor_scene(resources);
            return false;
        }
        self.history_redo_with(resources)
    }

    pub fn paste_text(&mut self, text: &str) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            if ui.table_focus_active() {
                return ui.table_paste_transfer_with(resources, text);
            }
            let Some(id) = ui.focused.filter(|id| ui.is_editable_enabled(*id)) else {
                return false;
            };
            if ui.is_rich_node(id) {
                return ui.rich_paste_text(resources, id, text);
            }
            let text = if ui.is_multiline_node(id) {
                text.to_string()
            } else {
                sanitize_single_line(text)
            };
            ui.finish_edit_session();
            let changed = if let Some(editor) = ui.editors.get_mut(&id) {
                if editor.has_preedit() {
                    editor.cancel_preedit();
                    ui.ime_preedit = None;
                }
                editor.insert(&text)
            } else {
                false
            };
            if changed {
                ui.commit_editor_isolated(resources, id);
            }
            changed
        })
    }

    pub fn paste_transfer(
        &mut self,
        data: &TransferData,
    ) -> Result<bool, spes_transfer::TransferError> {
        let plain = data.paste_text()?;
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            if ui.table_focus_active() {
                return Ok(ui.table_paste_transfer_with(resources, &plain));
            }
            let Some(id) = ui.focused.filter(|id| ui.is_editable_enabled(*id)) else {
                return Ok(false);
            };
            Ok(ui.paste_transfer_into_with(resources, id, data, &plain))
        })
    }

    fn paste_transfer_into_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        data: &TransferData,
        plain: &str,
    ) -> bool {
        if self.is_rich_node(id) {
            let changed = self.rich_paste_transfer(resources, id, plain, data);
            return changed;
        }
        let multiline = self.is_multiline_node(id);
        let plain = if multiline {
            plain.to_string()
        } else {
            sanitize_single_line(plain)
        };
        let role = self.document.node(id).role();
        let rich = if !role.is_password()
            && (data.raw_html().is_some()
                || data.raw_rtf().is_some()
                || data.raw_markdown().is_some())
        {
            data.rich_text().map(|rich| {
                let rich = normalize_rich_text(&rich);
                if multiline {
                    rich
                } else {
                    sanitize_rich_text(&rich)
                }
            })
        } else {
            None
        };
        let changed = if let Some(rich) = rich.filter(|rich| !rich.text().is_empty()) {
            let Some(base) = self.editors.get(&id).map(|editor| editor.format().clone()) else {
                return false;
            };
            let spans = rich_text_to_editor_spans(&rich, &base, self.color_scheme);
            self.ime_preedit = None;
            self.finish_edit_session();
            self.editors.get_mut(&id).is_some_and(|editor| {
                editor.cancel_preedit();
                editor.insert_rich(&spans)
            })
        } else {
            self.ime_preedit = None;
            self.finish_edit_session();
            self.editors.get_mut(&id).is_some_and(|editor| {
                editor.cancel_preedit();
                editor.insert(&plain)
            })
        };
        if changed {
            self.commit_editor_isolated(resources, id);
        } else {
            self.refresh_editor_scene(resources);
        }
        changed
    }

    pub fn selection_transfer(&self) -> Option<TransferData> {
        let id = self.focused?;
        if self.document.node(id).role().is_password() {
            return None;
        }
        if let Some(transfer) = self.table_selection_transfer() {
            return Some(transfer);
        }
        if let Some(transfer) = self.rich_selection_transfer() {
            return Some(transfer);
        }
        let editor = self.editors.get(&id)?;
        let range = editor.selection_range()?;
        let selected = editor.copy_selection()?;
        let mut spans = Vec::new();
        let mut byte_cursor = 0usize;
        let mut char_cursor = 0usize;
        for (text, format) in editor.formatted_spans() {
            let run_start = byte_cursor;
            let run_end = run_start + text.len();
            byte_cursor = run_end;
            let chars = text.chars().count();
            let char_start = char_cursor;
            char_cursor += chars;
            let clipped_start = run_start.max(range.start);
            let clipped_end = run_end.min(range.end);
            if clipped_start >= clipped_end {
                continue;
            }
            let local_start = text[..clipped_start - run_start].chars().count();
            let local_end = text[..clipped_end - run_start].chars().count();
            let patch =
                spes_text::TextFormatPatch::diff(&spes_text::TextFormat::default(), &format);
            let properties =
                spes_document::text_style_patch_to_properties(&text_style_patch_from_text(&patch));
            if !properties.is_empty() {
                spans.push(RichTextSpan::new(
                    char_start + local_start,
                    char_start + local_end,
                    properties,
                ));
            }
        }
        let rich = RichText::new(selected, spans);
        Some(TransferData::from_rich(&rich))
    }

    pub fn color_scheme(&self) -> ColorScheme {
        self.color_scheme
    }

    pub fn locale(&self) -> &Locale {
        self.store.localizer().locale()
    }

    pub fn set_locale(&mut self, locale: Locale) -> bool {
        self.with_resources(|ui, resources| ui.set_locale_with(resources, locale))
    }

    fn set_locale_with(&mut self, resources: &mut UiResources, locale: Locale) -> bool {
        if self.store.localizer().locale() == &locale {
            return false;
        }
        let localizer = Rc::new(Localizer::new(self.document.catalog(), locale));
        self.store.set_localizer(localizer);
        self.relocalize = true;
        self.update_with(resources);
        true
    }

    pub fn set_diagnostic_markers(&mut self, enabled: bool) {
        if self.diagnostic_markers == enabled {
            return;
        }
        self.diagnostic_markers = enabled;
        self.with_resources(|ui, resources| {
            ui.scene_painter.invalidate_all();
            ui.paint_scene(resources);
            ui.generation += 1;
        });
    }

    pub fn diagnostic_markers(&self) -> bool {
        self.diagnostic_markers
    }

    pub fn set_color_scheme(&mut self, scheme: ColorScheme) -> bool {
        self.with_resources(|ui, resources| {
            if ui.color_scheme == scheme {
                return false;
            }
            ui.color_scheme = scheme;
            ui.apply_theme_tokens();
            ui.layout.set_color_scheme(scheme);
            ui.relocalize = true;
            ui.update_with(resources);
            true
        })
    }

    pub fn high_contrast(&self) -> bool {
        self.high_contrast
    }

    pub fn set_high_contrast(&mut self, high_contrast: bool) -> bool {
        self.with_resources(|ui, resources| {
            if ui.high_contrast == high_contrast {
                return false;
            }
            ui.high_contrast = high_contrast;
            ui.apply_theme_tokens();
            ui.update_with(resources);
            true
        })
    }

    fn apply_theme_tokens(&mut self) {
        if !self.document.theme().is_empty() {
            let resolved = self
                .document
                .theme()
                .resolve_with(self.color_scheme, self.high_contrast);
            self.store.set_exact(&Path::parse("theme"), resolved);
        }
    }

    pub fn select_all(&mut self) -> bool {
        self.with_resources(|ui, resources| ui.select_all_with(resources))
    }

    pub(crate) fn select_all_with(&mut self, resources: &mut UiResources) -> bool {
        if self.table_focus_active() {
            let table = self
                .focused
                .and_then(|id| self.table_cell_focus(id))
                .expect("the table focus resolves its table");
            return self.table_select_all_with(resources, table);
        }
        let Some(id) = self
            .focused
            .filter(|id| self.document.contains(*id) && self.is_editable_enabled(*id))
        else {
            return false;
        };
        if self.is_rich_node(id) {
            return self.rich_select_all(resources, id);
        }
        self.cancel_preedit_for(Some(id));
        if let Some(editor) = self.editors.get_mut(&id) {
            editor.select_all();
        }
        self.refresh_editor_scene(resources);
        true
    }

    pub(crate) fn clear_selection_with(&mut self, resources: &mut UiResources) -> bool {
        let Some(id) = self
            .focused
            .filter(|id| self.document.contains(*id) && self.is_editable_enabled(*id))
        else {
            return false;
        };
        let changed = if self.is_rich_node(id) {
            self.rich_editors
                .get_mut(&id)
                .is_some_and(spes_text::RichTextEditor::clear_selection)
        } else {
            let changed = self
                .editors
                .get_mut(&id)
                .is_some_and(|editor| editor.has_selection());
            if changed {
                self.cancel_preedit_for(Some(id));
                if let Some(editor) = self.editors.get_mut(&id) {
                    editor.clear_selection(&mut resources.text);
                }
            }
            changed
        };
        if changed {
            self.refresh_editor_scene(resources);
        }
        changed
    }

    pub fn style_selection(&mut self, patch: spes_document::TextStylePatch) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let Some(id) = ui.focused.filter(|id| ui.is_editable_enabled(*id)) else {
                return false;
            };
            if ui.is_rich_node(id) {
                return ui.rich_apply_patch(resources, id, &patch);
            }
            ui.apply_editor_patch(resources, id, &patch)
        })
    }

    pub fn selected_spans(&self) -> Option<Vec<(String, spes_text::TextFormat)>> {
        let id = self.focused?;
        if self.document.node(id).role().is_password() {
            return None;
        }
        self.editors.get(&id).map(TextEditor::formatted_spans)
    }

    pub(crate) fn apply_editor_patch(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        patch: &spes_document::TextStylePatch,
    ) -> bool {
        let converted = text_format_patch(patch, self.color_scheme);
        if self.document.node(id).role().is_password() {
            return false;
        }
        let Some(editor) = self.editors.get_mut(&id) else {
            return false;
        };
        if !editor.apply_patch(&converted) {
            return false;
        }
        self.finish_edit_session();
        self.commit_editor_isolated(resources, id);
        true
    }

    pub(crate) fn toggle_selection_style(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        shortcut: char,
    ) -> bool {
        if self.is_rich_node(id) {
            return self.rich_toggle_style(resources, id, shortcut);
        }
        let Some(editor) = self.editors.get(&id) else {
            return false;
        };
        let index = editor
            .selection_range()
            .map_or(editor.format_at(0), |range| editor.format_at(range.start));
        let patch = match shortcut {
            'b' => spes_document::TextStylePatch {
                weight: Some(if index.weight >= 700 { 400 } else { 700 }),
                ..spes_document::TextStylePatch::default()
            },
            'i' => spes_document::TextStylePatch {
                style: Some(match index.style {
                    spes_text::FontStyle::Italic => spes_document::FontStyle::Normal,
                    _ => spes_document::FontStyle::Italic,
                }),
                ..spes_document::TextStylePatch::default()
            },
            'u' => spes_document::TextStylePatch {
                decoration: Some(spes_document::TextDecoration {
                    underline: match index.decoration.underline {
                        spes_text::UnderlineStyle::None => spes_document::UnderlineStyle::Single,
                        _ => spes_document::UnderlineStyle::None,
                    },
                    strikethrough: index.decoration.strikethrough,
                    overline: index.decoration.overline,
                }),
                ..spes_document::TextStylePatch::default()
            },
            's' => spes_document::TextStylePatch {
                decoration: Some(spes_document::TextDecoration {
                    underline: match index.decoration.underline {
                        spes_text::UnderlineStyle::None => spes_document::UnderlineStyle::None,
                        spes_text::UnderlineStyle::Single => spes_document::UnderlineStyle::Single,
                        spes_text::UnderlineStyle::Double => spes_document::UnderlineStyle::Double,
                    },
                    strikethrough: !index.decoration.strikethrough,
                    overline: index.decoration.overline,
                }),
                ..spes_document::TextStylePatch::default()
            },
            _ => return false,
        };
        self.apply_editor_patch(resources, id, &patch)
    }

    pub(crate) fn command_target_node(&self) -> Option<NodeId> {
        self.focused
            .filter(|id| self.is_editable_enabled(*id))
            .or_else(|| {
                self.last_editable
                    .filter(|id| self.is_editable_enabled(*id))
            })
    }

    pub fn take_events(&mut self) -> Vec<UiEvent> {
        std::mem::take(&mut self.events)
    }

    fn scroll_target(&self, point: Point) -> Option<NodeId> {
        for id in spes_document::paint_order(&self.document, &self.resolved)
            .into_iter()
            .rev()
        {
            if !self.in_pointer_scope(id) {
                continue;
            }
            if self.overlay_root().is_some() && !self.overlay_contains(id) {
                continue;
            }
            let Some(resolved) = self.resolved.get(&id) else {
                continue;
            };
            if resolved.style.overflow != Overflow::Scroll
                || !resolved.is_shown()
                || resolved.style.pointer_events == PointerEvents::None
            {
                continue;
            }
            let Some(rect) = self.layout.rect(id) else {
                continue;
            };
            let local = self.layout.transform(id).inverse().apply(point);
            let inside = if resolved.style.path.is_some() {
                resolved.style.contains_shape(*rect, local)
            } else {
                rect.contains(local)
            };
            if !inside
                || !resolved.style.contains_clip_path(*rect, local)
                || self.clipped_by_ancestor(id, point)
            {
                continue;
            }
            if self
                .scrolls
                .get(&id)
                .is_some_and(|state| state.limit.width > 0.0 || state.limit.height > 0.0)
            {
                return Some(id);
            }
        }
        None
    }

    pub fn scroll_at(&mut self, point: Point, delta: Point) -> bool {
        self.scroll(
            point,
            ScrollInput {
                delta,
                source: ScrollSource::Wheel,
                phase: ScrollPhase::Moved,
            },
        )
    }

    pub fn scroll_to(&mut self, id: NodeId, offset: Point) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let Some(state) = ui.scrolls.get_mut(&id) else {
                return false;
            };
            if !state.scroll_to(offset) {
                return false;
            }
            let target = state.offset;
            ui.layout.set_scroll_offset(id, target);
            ui.settle_scroll(resources);
            true
        })
    }

    fn settle_scroll(&mut self, resources: &mut UiResources) {
        self.layout.refresh_scrolled(&self.document);
        if self.reduce_motion {
            let ids: Vec<NodeId> = self.scrolls.keys().copied().collect();
            let mut snapped = false;
            for id in ids {
                let Some(state) = self.scrolls.get(&id) else {
                    continue;
                };
                if !state.is_resting() {
                    continue;
                }
                let Some(target) = self.snap_target_for(id, state.offset, state.limit) else {
                    continue;
                };
                let moved = {
                    let state = self.scrolls.get_mut(&id).expect("the scroll state exists");
                    state.scroll_to(target).then_some(state.offset)
                };
                if let Some(offset) = moved
                    && self.layout.set_scroll_offset(id, offset)
                {
                    snapped = true;
                }
            }
            if snapped {
                self.layout.refresh_scrolled(&self.document);
            }
        }
        self.reconcile_layout(resources, false, true);
        self.refresh_editor_scene(resources);
        if self.tooltip.is_some() && self.sync_tooltip_with(resources) {
            self.update_with(resources);
        }
    }

    fn snap_axis_targets(
        &self,
        id: NodeId,
        offset: Point,
        limit: Size,
    ) -> (Option<f32>, Option<f32>) {
        let Some(style) = self.resolved.get(&id).map(|resolved| &resolved.style) else {
            return (None, None);
        };
        let snap = style.scroll_snap_type;
        if snap.axis == ScrollSnapAxis::None {
            return (None, None);
        }
        let Some(rect) = self.layout.rect(id).copied() else {
            return (None, None);
        };
        let border = style.border_width;
        let viewport = Rect::new(
            rect.origin.x + border.left,
            rect.origin.y + border.top,
            (rect.size.width - border.left - border.right).max(0.0),
            (rect.size.height - border.top - border.bottom).max(0.0),
        );
        if viewport.is_empty() {
            return (None, None);
        }
        let padding = style.scroll_padding;
        let mut screens: Vec<(Rect, ScrollSnapAlign, Edges)> = Vec::new();
        let mut stack: Vec<NodeId> = self
            .document
            .node(id)
            .children()
            .iter()
            .rev()
            .copied()
            .collect();
        while let Some(node) = stack.pop() {
            let Some(resolved) = self.resolved.get(&node) else {
                continue;
            };
            if !resolved.is_shown() {
                continue;
            }
            let node_style = &resolved.style;
            let is_nested_scroll = node_style.overflow == Overflow::Scroll;
            if !node_style.scroll_snap_align.is_none()
                && let Some(rect) = self.layout.rect(node).copied()
            {
                screens.push((rect, node_style.scroll_snap_align, node_style.scroll_margin));
            }
            if is_nested_scroll {
                continue;
            }
            for child in self.document.node(node).children().iter().rev() {
                stack.push(*child);
            }
        }
        let mut x = None;
        let mut y = None;
        if snap.snaps_x() {
            let candidates =
                axis_snap_candidates(&screens, true, viewport, padding, offset.x, limit.width);
            x = select_snap(&candidates, offset.x, viewport.size.width, snap.strictness);
        }
        if snap.snaps_y() {
            let candidates =
                axis_snap_candidates(&screens, false, viewport, padding, offset.y, limit.height);
            y = select_snap(&candidates, offset.y, viewport.size.height, snap.strictness);
        }
        (x, y)
    }

    fn snap_target_for(&self, id: NodeId, offset: Point, limit: Size) -> Option<Point> {
        let (x, y) = self.snap_axis_targets(id, offset, limit);
        let target = Point::new(x.unwrap_or(offset.x), y.unwrap_or(offset.y));
        ((target.x - offset.x).abs() > 0.01 || (target.y - offset.y).abs() > 0.01).then_some(target)
    }

    pub fn scroll_offset(&self, id: NodeId) -> Option<Point> {
        self.scrolls.get(&id).map(|state| state.offset)
    }

    pub fn scroll_limit(&self, id: NodeId) -> Option<Size> {
        self.scrolls.get(&id).map(|state| state.limit)
    }

    fn scroll_node(&mut self, resources: &mut UiResources, id: NodeId, delta: Point) -> bool {
        let Some(state) = self.scrolls.get_mut(&id) else {
            return false;
        };
        let before = state.offset;
        state.scroll_by(delta);
        if self.reduce_motion {
            state.finish();
        }
        let offset = state.offset;
        if offset == before {
            return false;
        }
        self.layout.set_scroll_offset(id, offset);
        self.settle_scroll(resources);
        true
    }

    fn scroll_key_with(&mut self, resources: &mut UiResources, input: &KeyInput) -> bool {
        let Some(focused) = self.focused else {
            return false;
        };
        if self.tree_nodes.contains_key(&focused) {
            return false;
        }
        let mut target = None;
        let mut current = Some(focused);
        while let Some(id) = current {
            if self
                .scrolls
                .get(&id)
                .is_some_and(|state| state.limit.width > 0.0 || state.limit.height > 0.0)
            {
                target = Some(id);
                break;
            }
            current = self.document.node(id).parent();
        }
        let Some(id) = target else {
            return false;
        };
        let rect = *self
            .layout
            .rect(id)
            .expect("the scroll container has a layout rect");
        let border = self
            .resolved
            .get(&id)
            .expect("the scroll container is resolved")
            .style
            .border_width;
        let limit = self.scrolls[&id].limit;
        let offset = self.scrolls[&id].offset;
        let width = (rect.size.width - border.left - border.right).max(1.0);
        let height = (rect.size.height - border.top - border.bottom).max(1.0);
        let horizontal_page = input.modifiers.shift || limit.height <= 0.0;
        let next = match input.key {
            Key::Named(NamedKey::PageUp) if horizontal_page => {
                Point::new(offset.x - width, offset.y)
            }
            Key::Named(NamedKey::PageDown) if horizontal_page => {
                Point::new(offset.x + width, offset.y)
            }
            Key::Named(NamedKey::PageUp) => Point::new(offset.x, offset.y - height),
            Key::Named(NamedKey::PageDown) => Point::new(offset.x, offset.y + height),
            Key::Named(NamedKey::Home) if input.modifiers.shift => Point::new(0.0, offset.y),
            Key::Named(NamedKey::End) if input.modifiers.shift => Point::new(limit.width, offset.y),
            Key::Named(NamedKey::Home) => Point::new(0.0, 0.0),
            Key::Named(NamedKey::End) => Point::new(limit.width, limit.height),
            _ => return false,
        };
        let state = self.scrolls.get_mut(&id).expect("the scroll state exists");
        if state.scroll_to(next) {
            let offset = state.offset;
            self.layout.set_scroll_offset(id, offset);
            self.settle_scroll(resources);
        }
        true
    }

    fn scroll_into_view(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        let mut ancestors = Vec::new();
        let mut current = self.document.node(id).parent();
        while let Some(ancestor) = current {
            if self.scrolls.contains_key(&ancestor) {
                ancestors.push(ancestor);
            }
            current = self.document.node(ancestor).parent();
        }
        let mut changed = false;
        for ancestor in ancestors {
            let node_rect = *self
                .layout
                .rect(id)
                .expect("the revealed node has a layout rect");
            let ancestor_rect = *self
                .layout
                .rect(ancestor)
                .expect("the scroll container has a layout rect");
            let resolved = self
                .resolved
                .get(&ancestor)
                .expect("the scroll container is resolved");
            let visible = ancestor_rect.inset(resolved.style.border_width);
            let mut offset = self.scrolls[&ancestor].offset;
            if node_rect.origin.x < visible.origin.x {
                offset.x += node_rect.origin.x - visible.origin.x;
            } else if node_rect.right() > visible.right() {
                offset.x += node_rect.right() - visible.right();
            }
            if node_rect.origin.y < visible.origin.y {
                offset.y += node_rect.origin.y - visible.origin.y;
            } else if node_rect.bottom() > visible.bottom() {
                offset.y += node_rect.bottom() - visible.bottom();
            }
            let state = self
                .scrolls
                .get_mut(&ancestor)
                .expect("the scroll state exists");
            if state.scroll_to(offset) {
                let target = state.offset;
                self.layout.set_scroll_offset(ancestor, target);
                self.layout.refresh_scrolled(&self.document);
                changed = true;
            }
        }
        if changed {
            self.settle_scroll(resources);
        }
        changed
    }

    pub fn is_editing(&self) -> bool {
        self.focused.is_some_and(|id| self.is_editable_enabled(id))
    }

    pub fn is_clipboard_active(&self) -> bool {
        self.is_editing() || self.table_focus_active()
    }

    pub fn wants_ime(&self) -> bool {
        self.is_editing()
    }

    pub fn ime(&mut self, event: ImeEvent) -> UiEvent {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let focused = ui.focused.filter(|id| ui.is_editable_enabled(*id));
            if focused.is_some_and(|id| ui.is_rich_node(id)) {
                let id = focused.expect("the focused rich editor exists");
                match &event {
                    ImeEvent::Preedit { text, cursor } => {
                        if text.is_empty() {
                            ui.ime_preedit = None;
                        } else {
                            ui.ime_preedit = Some((text.clone(), *cursor));
                        }
                        let changed = ui
                            .rich_editors
                            .get_mut(&id)
                            .is_some_and(|editor| editor.set_preedit(text));
                        if changed || text.is_empty() {
                            ui.refresh_editor_scene(resources);
                        }
                    }
                    ImeEvent::Commit(text) => {
                        ui.ime_preedit = None;
                        ui.cancel_preedit_for(Some(id));
                        ui.rich_insert_ime(resources, id, text);
                    }
                    ImeEvent::Disabled => {
                        ui.ime_preedit = None;
                        if ui.cancel_preedit_for(Some(id)) {
                            ui.refresh_editor_scene(resources);
                        }
                    }
                    ImeEvent::Enabled => {}
                }
                return UiEvent::Ime(event);
            }
            match &event {
                ImeEvent::Preedit { text, cursor } => {
                    if text.is_empty() {
                        ui.ime_preedit = None;
                    } else {
                        ui.ime_preedit = Some((text.clone(), *cursor));
                    }
                    if let Some(id) = focused
                        && let Some(editor) = ui.editors.get_mut(&id)
                    {
                        editor.set_preedit(text);
                        ui.refresh_editor_scene(resources);
                    }
                }
                ImeEvent::Commit(text) => {
                    ui.ime_preedit = None;
                    if let Some(id) = focused {
                        let text = if ui.is_multiline_node(id) {
                            text.clone()
                        } else {
                            sanitize_single_line(text)
                        };
                        let changed = ui.editors.get_mut(&id).is_some_and(|editor| {
                            editor.cancel_preedit();
                            editor.insert(&text)
                        });
                        ui.finish_edit(resources, id, changed);
                    }
                }
                ImeEvent::Disabled => {
                    ui.ime_preedit = None;
                    if let Some(id) = focused
                        && let Some(editor) = ui.editors.get_mut(&id)
                        && editor.cancel_preedit()
                    {
                        ui.refresh_editor_scene(resources);
                    }
                }
                ImeEvent::Enabled => {}
            }
            UiEvent::Ime(event)
        })
    }

    pub fn ime_preedit(&self) -> Option<(&str, Option<(usize, usize)>)> {
        self.ime_preedit
            .as_ref()
            .map(|(text, cursor)| (text.as_str(), *cursor))
    }

    pub fn ime_cursor_area(&mut self) -> Option<Rect> {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let id = ui.focused.filter(|id| ui.is_editable_enabled(*id))?;
            let (origin, width) = ui.text_input_geometry(id)?;
            let caret = if ui.is_rich_node(id) {
                let layout = {
                    let editor = ui.rich_editors.get(&id)?;
                    ui.rich_editor_layout(resources, id, editor)?
                };
                let scroll = ui.rich_editors.get(&id)?.scroll_y();
                let mut caret = ui
                    .rich_editors
                    .get_mut(&id)?
                    .caret_rect(&mut resources.text, &layout)?;
                caret.origin.y -= scroll;
                caret
            } else {
                let (expected, format) = {
                    let resolved = ui.resolved.get(&id)?;
                    (
                        resolved.text.clone().unwrap_or_default(),
                        text_format(&resolved.style.text),
                    )
                };
                let scroll = ui.editors.get(&id)?.scroll_y();
                let scroll_x = ui.editors.get(&id)?.scroll_x();
                let mut caret = ui
                    .editors
                    .get_mut(&id)?
                    .layout(&mut resources.text, &expected, &format, Some(width))
                    .caret?;
                caret.origin.x -= scroll_x;
                caret.origin.y -= scroll;
                caret
            };
            let local = Rect::new(
                origin.x + caret.origin.x,
                origin.y + caret.origin.y,
                caret.size.width.max(1.0),
                caret.size.height,
            );
            Some(ui.layout.transform(id).bounds(local))
        })
    }

    pub fn semantics(&self) -> Semantics {
        let mut resources = self
            .resources
            .lock()
            .expect("ui resources are not borrowed recursively");
        semantics::build(
            semantics::SemanticsInput {
                document: &self.document,
                store: &self.store,
                resolved: &self.resolved,
                layout: &self.layout,
                focused: self.focused,
                color_scheme: self.color_scheme,
                scrolls: &self.scrolls,
                editors: &self.editors,
                rich_editors: &self.rich_editors,
                overlay: self.overlay_root(),
                select: self
                    .select_overlay
                    .as_ref()
                    .map(|overlay| semantics::SelectSemantics {
                        select: overlay.select,
                        panel: overlay.panel,
                        active: overlay.active_option(),
                    }),
                date: self
                    .date_overlay
                    .as_ref()
                    .map(|overlay| semantics::DateSemantics {
                        input: overlay.input,
                        panel: overlay.panel,
                        active: overlay.active_node(),
                    }),
            },
            &mut resources.text,
        )
    }

    pub fn debug_overlay(&mut self, text: Option<&str>) {
        self.with_resources(|ui, resources| {
            if let Some(text) = text {
                let template = Template::literal(text);
                if let Some(id) = ui.debug_overlay {
                    if !ui.document.contains(id) {
                        ui.debug_overlay = None;
                    } else if ui.document.node(id).text() != Some(&template) {
                        ui.document.set_text(id, template.clone());
                    } else {
                        return;
                    }
                }
                if ui.debug_overlay.is_none() {
                    let style = spes_document::Style {
                        position: spes_document::Position::Fixed,
                        z_index: Some(1_000_000),
                        inset: spes_document::Insets {
                            left: spes_document::Dimension::Length(8.0),
                            top: spes_document::Dimension::Length(8.0),
                            ..spes_document::Insets::default()
                        },
                        padding: Edges::new(6.0, 10.0, 6.0, 10.0),
                        background: spes_document::Background::solid(
                            spes_color::Color::from_rgba8(0, 0, 0, 180),
                        ),
                        radius: Corners {
                            top_left: 4.0,
                            top_right: 4.0,
                            bottom_right: 4.0,
                            bottom_left: 4.0,
                        },
                        text: spes_document::TextStyle {
                            color: spes_color::Color::from_rgba8(255, 255, 255, 255),
                            size: 12.0,
                            line_height: Some(16.0),
                            family: Some("monospace".to_string()),
                            ..spes_document::TextStyle::default()
                        },
                        width: spes_document::Dimension::Auto,
                        height: spes_document::Dimension::Auto,
                        ..spes_document::Style::default()
                    };
                    let node = spes_document::Node::new_text(None, template).with_style(style);
                    let root = ui.document.root();
                    let id = ui.document.add_node(root, node);
                    ui.debug_overlay = Some(id);
                }
                ui.update_with(resources);
            } else if let Some(id) = ui.debug_overlay.take()
                && ui.document.contains(id)
            {
                ui.document.remove_node(id);
                ui.update_with(resources);
            }
        });
    }

    pub fn semantic_action(
        &mut self,
        id: impl Into<SemanticId>,
        action: SemanticAction,
    ) -> Option<UiEvent> {
        self.semantic_action_id(id.into(), action)
    }

    pub fn semantic_action_id(
        &mut self,
        id: SemanticId,
        action: SemanticAction,
    ) -> Option<UiEvent> {
        self.with_resources(|ui, resources| match id {
            SemanticId::Node(node) => ui.document_semantic_action(resources, node, action),
            SemanticId::Rich { editor, key } => {
                ui.rich_semantic_action(resources, editor, key, action)
            }
        })
    }

    fn document_semantic_action(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        action: SemanticAction,
    ) -> Option<UiEvent> {
        let ui = self;
        ui.update_with(resources);
        let resolved = ui
            .resolved
            .get(&id)
            .unwrap_or_else(|| panic!("node {id:?} is resolved"));
        let role = ui.document.node(id).role();
        if !resolved.is_shown() || resolved.disabled || ui.is_modal_background(id) {
            return None;
        }
        match action {
            SemanticAction::Click => {
                if !ui.is_actionable_node(id)
                    && !ui.select_overlay_contains(id)
                    && !ui.date_overlay_contains(id)
                {
                    return None;
                }
                if ui.select_overlay_contains(id) {
                    ui.select_option_click_with(resources, id);
                    return Some(UiEvent::Click(id));
                }
                if ui.date_overlay_contains(id) {
                    ui.date_overlay_click_with(resources, id);
                    return Some(UiEvent::Click(id));
                }
                if ui.menu_click_with(resources, id) {
                    return Some(UiEvent::Click(id));
                }
                if ui.is_focusable_node(id) {
                    ui.set_focus_with(resources, Some(id));
                }
                Some(ui.trigger_click_with(resources, id, crate::input::Modifiers::default()))
            }
            SemanticAction::Expand => {
                if role.is_select() {
                    return ui
                        .open_select_with(resources, id)
                        .then_some(UiEvent::Click(id));
                }
                if role.is_date_input() {
                    return ui
                        .open_date_with(resources, id)
                        .then_some(UiEvent::Click(id));
                }
                if ui.menu_expand_with(resources, id) {
                    return Some(UiEvent::Click(id));
                }
                ui.expand_item_with(resources, id, true)
            }
            SemanticAction::Collapse => {
                if role.is_select() {
                    let open = ui.select_overlay.is_some();
                    if open {
                        ui.close_select_with(resources);
                    }
                    return open.then_some(UiEvent::Click(id));
                }
                if role.is_date_input() {
                    let open = ui.date_overlay.is_some();
                    if open {
                        ui.close_date_with(resources);
                    }
                    return open.then_some(UiEvent::Click(id));
                }
                if ui.menu_collapse_with(resources, id) {
                    return Some(UiEvent::Click(id));
                }
                ui.expand_item_with(resources, id, false)
            }
            SemanticAction::Select => {
                if let Some(event) = ui.table_semantic_select_with(resources, id, false) {
                    return Some(event);
                }
                if let Some(event) = ui.table_semantic_row_select_with(resources, id, false) {
                    return Some(event);
                }
                ui.select_item_with(resources, id, false)
                    .map(|(node, selected)| UiEvent::SelectionChanged { node, selected })
            }
            SemanticAction::ToggleSelected => {
                if let Some(event) = ui.table_semantic_select_with(resources, id, true) {
                    return Some(event);
                }
                if let Some(event) = ui.table_semantic_row_select_with(resources, id, true) {
                    return Some(event);
                }
                ui.select_item_with(resources, id, true)
                    .map(|(node, selected)| UiEvent::SelectionChanged { node, selected })
            }
            SemanticAction::Sort => {
                if let Some(event) = ui.table_header_sort_with(resources, id) {
                    return Some(event);
                }
                if !role.is_header() {
                    return None;
                }
                Some(ui.sort_event_with(resources, id))
            }
            SemanticAction::Reorder(direction) => {
                let (list, from) = ui.reorder_candidate_at(id)?;
                let count = ui.list_item_count(list);
                let columns = ui.document.node(list).list_columns();
                let list_direction = ui
                    .resolved
                    .get(&list)
                    .map_or(spes_document::Direction::Column, |resolved| {
                        resolved.style.direction
                    });
                let to = crate::lists::reorder_destination(
                    count,
                    from,
                    columns,
                    list_direction,
                    direction,
                )?;
                ui.reorder_list_item_with(resources, list, from, to);
                None
            }
            SemanticAction::ShowContextMenu => {
                if ui.context_menu_for_node_with(resources, id) {
                    return Some(UiEvent::Click(id));
                }
                None
            }
            SemanticAction::Focus => {
                if !ui.is_focusable_node(id) {
                    return None;
                }
                ui.set_focus_with(resources, Some(id));
                ui.scroll_into_view(resources, id);
                Some(UiEvent::FocusChanged(Some(id)))
            }
            SemanticAction::Blur => {
                if ui.focused != Some(id) {
                    return None;
                }
                ui.set_focus_with(resources, None);
                Some(UiEvent::FocusChanged(None))
            }
            SemanticAction::ScrollUp
            | SemanticAction::ScrollDown
            | SemanticAction::ScrollLeft
            | SemanticAction::ScrollRight => {
                if !ui.scrolls.contains_key(&id) {
                    return None;
                }
                let rect = *ui.layout.rect(id)?;
                let delta = match action {
                    SemanticAction::ScrollUp => Point::new(0.0, -rect.size.height * 0.9),
                    SemanticAction::ScrollDown => Point::new(0.0, rect.size.height * 0.9),
                    SemanticAction::ScrollLeft => Point::new(-rect.size.width * 0.9, 0.0),
                    SemanticAction::ScrollRight => Point::new(rect.size.width * 0.9, 0.0),
                    _ => Point::ZERO,
                };
                ui.scroll_node(resources, id, delta);
                None
            }
            SemanticAction::ScrollIntoView => {
                ui.scroll_into_view(resources, id);
                None
            }
            SemanticAction::SetScrollOffset(offset) => {
                let state = ui.scrolls.get_mut(&id)?;
                if !state.scroll_to(offset) {
                    return None;
                }
                let target = state.offset;
                ui.layout.set_scroll_offset(id, target);
                ui.settle_scroll(resources);
                None
            }
            SemanticAction::SetValue(text) => {
                if role.is_date_input() {
                    return ui.date_semantic_set_value_with(resources, id, text);
                }
                if role.is_time_input() {
                    return ui.time_semantic_set_value_with(resources, id, text);
                }
                if role.is_datetime_input() {
                    return ui.datetime_semantic_set_value_with(resources, id, text);
                }
                if !ui.is_editable_enabled(id) {
                    return None;
                }
                if ui.is_rich_node(id) {
                    ui.rich_set_value(resources, id, &text);
                    return Some(UiEvent::TextChanged { node: id, text });
                }
                if let Some(editor) = ui.editors.get_mut(&id) {
                    editor.set_text(&mut resources.text, &text);
                }
                ui.commit_editor_isolated(resources, id);
                Some(UiEvent::TextChanged { node: id, text })
            }
            SemanticAction::Increment | SemanticAction::Decrement => {
                if role.is_time_input() || role.is_datetime_input() {
                    let direction = match action {
                        SemanticAction::Increment => 1.0,
                        SemanticAction::Decrement => -1.0,
                        _ => {
                            unreachable!("the temporal adjustment action is increment or decrement")
                        }
                    };
                    return ui.temporal_semantic_step_with(resources, id, direction);
                }
                if !ui.is_range_writable(id) {
                    return None;
                }
                let numeric = ui.resolved.get(&id).and_then(|resolved| resolved.numeric)?;
                let direction = match action {
                    SemanticAction::Increment => 1.0,
                    SemanticAction::Decrement => -1.0,
                    _ => unreachable!("the numeric adjustment action is increment or decrement"),
                };
                ui.set_numeric_value_with(resources, id, numeric.stepped(direction))
            }
            SemanticAction::SetNumericValue(value) => {
                ui.set_numeric_value_with(resources, id, value)
            }
            SemanticAction::SetTextSelection { anchor, focus } => {
                if !ui.is_editable(id) {
                    return None;
                }
                if ui.is_rich_node(id) {
                    let content = ui.rich_editors.get(&id)?.semantic_text();
                    let anchor = grapheme_byte_offset(&content, anchor);
                    let focus = grapheme_byte_offset(&content, focus);
                    if ui.is_focusable_node(id) && ui.focused != Some(id) {
                        ui.set_focus_with(resources, Some(id));
                    }
                    ui.rich_set_text_selection(resources, id, anchor, focus);
                    return None;
                }
                let content = ui
                    .editors
                    .get(&id)
                    .map(|editor| editor.content().to_string())?;
                let anchor = grapheme_byte_offset(&content, anchor);
                let focus = grapheme_byte_offset(&content, focus);
                if ui.is_focusable_node(id) && ui.focused != Some(id) {
                    ui.set_focus_with(resources, Some(id));
                }
                if let Some(editor) = ui.editors.get_mut(&id) {
                    editor.set_selection_offsets(anchor, focus);
                }
                ui.refresh_editor_scene(resources);
                None
            }
            SemanticAction::ReplaceSelectedText(text) => {
                if !ui.is_editable_enabled(id) {
                    return None;
                }
                if ui.is_rich_node(id) {
                    let value = ui.rich_replace_selected_text(resources, id, &text)?;
                    return Some(UiEvent::TextChanged {
                        node: id,
                        text: value,
                    });
                }
                ui.cancel_preedit_for(Some(id));
                let changed = ui
                    .editors
                    .get_mut(&id)
                    .is_some_and(|editor| editor.insert(&text));
                if !changed {
                    return None;
                }
                let content = ui
                    .editors
                    .get(&id)
                    .expect("the edited field exists")
                    .content()
                    .to_string();
                ui.commit_editor_isolated(resources, id);
                Some(UiEvent::TextChanged {
                    node: id,
                    text: content,
                })
            }
            SemanticAction::RichNavigate(navigation) => {
                if ui.is_rich_node(id) {
                    ui.rich_navigate(resources, id, navigation);
                }
                None
            }
            SemanticAction::SelectAll => {
                if !ui.is_editable_enabled(id) {
                    return None;
                }
                if ui.focused != Some(id) {
                    ui.set_focus_with(resources, Some(id));
                }
                ui.select_all_with(resources);
                None
            }
            SemanticAction::ClearSelection => {
                if !ui.is_editable(id) || ui.focused != Some(id) {
                    return None;
                }
                ui.clear_selection_with(resources);
                None
            }
            SemanticAction::CopySelection => {
                if !ui.is_editable(id) || role.is_password() {
                    return None;
                }
                if ui.focused != Some(id) {
                    ui.set_focus_with(resources, Some(id));
                }
                ui.selection_transfer().map(UiEvent::CopyRequested)
            }
            SemanticAction::CutSelection => {
                if !ui.is_editable_enabled(id) || role.is_password() {
                    return None;
                }
                if ui.focused != Some(id) {
                    ui.set_focus_with(resources, Some(id));
                }
                let data = ui.selection_transfer()?;
                ui.cut_selection_with(resources)?;
                Some(UiEvent::CutRequested(data))
            }
        }
    }
}

fn rich_text_to_editor_spans(
    rich: &RichText,
    base: &spes_text::TextFormat,
    scheme: ColorScheme,
) -> Vec<(String, spes_text::TextFormat)> {
    let chars: Vec<char> = rich.text().chars().collect();
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    while cursor < chars.len() {
        let active = rich
            .spans()
            .iter()
            .find(|span| span.start <= cursor && cursor < span.end);
        let end = active.map_or_else(
            || {
                rich.spans()
                    .iter()
                    .filter(|span| span.start > cursor)
                    .map(|span| span.start)
                    .min()
                    .unwrap_or(chars.len())
            },
            |span| span.end,
        );
        let text: String = chars[cursor..end].iter().collect();
        let format = match active {
            Some(span) => {
                let mut patch = spes_document::text_style_patch_from_properties(&span.style);
                patch.resolve_color_scheme(scheme);
                let mut format = base.clone();
                text_format_patch(&patch, scheme).apply(&mut format);
                format
            }
            None => base.clone(),
        };
        spans.push((text, format));
        cursor = end;
    }
    spans
}

fn normalize_rich_text(rich: &RichText) -> RichText {
    if !rich.text().contains('\r') {
        return rich.clone();
    }
    let chars: Vec<char> = rich.text().chars().collect();
    let mut mapping = vec![0usize; chars.len() + 1];
    let mut text = String::with_capacity(rich.text().len());
    let mut new_index = 0usize;
    let mut index = 0usize;
    while index < chars.len() {
        mapping[index] = new_index;
        let character = chars[index];
        if character == '\r' {
            if chars.get(index + 1) == Some(&'\n') {
                mapping[index + 1] = new_index;
                index += 2;
            } else {
                index += 1;
            }
            text.push('\n');
            new_index += 1;
            if index < chars.len() {
                mapping[index] = new_index;
            }
            continue;
        }
        text.push(character);
        index += 1;
        new_index += 1;
    }
    mapping[chars.len()] = new_index;
    let mut spans = Vec::new();
    for span in rich.spans() {
        let start = mapping[span.start.min(chars.len())];
        let end = mapping[span.end.min(chars.len())];
        if start < end {
            spans.push(RichTextSpan::new(start, end, span.style.clone()));
        }
    }
    RichText::new(text, spans)
}

fn sanitize_rich_text(rich: &RichText) -> RichText {
    let chars: Vec<char> = rich.text().chars().collect();
    let mut mapping = vec![0usize; chars.len() + 1];
    let mut text = String::with_capacity(rich.text().len());
    let mut new_index = 0usize;
    let mut index = 0usize;
    while index < chars.len() {
        mapping[index] = new_index;
        let character = chars[index];
        if character == '\r' {
            if chars.get(index + 1) == Some(&'\n') {
                mapping[index + 1] = new_index;
                index += 2;
            } else {
                index += 1;
            }
            text.push(' ');
            new_index += 1;
            if index < chars.len() {
                mapping[index] = new_index;
            }
            continue;
        }
        if character == '\n' {
            text.push(' ');
        } else {
            text.push(character);
        }
        index += 1;
        new_index += 1;
    }
    mapping[chars.len()] = new_index;
    let mut spans = Vec::new();
    for span in rich.spans() {
        let start = mapping[span.start.min(chars.len())];
        let end = mapping[span.end.min(chars.len())];
        if start < end {
            spans.push(RichTextSpan::new(start, end, span.style.clone()));
        }
    }
    RichText::new(text, spans)
}

fn sanitize_single_line(text: &str) -> String {
    if !text.contains(['\r', '\n']) {
        return text.to_string();
    }
    let mut output = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' => {
                if characters.peek() == Some(&'\n') {
                    characters.next();
                }
                output.push(' ');
            }
            '\n' => output.push(' '),
            other => output.push(other),
        }
    }
    output
}

fn grapheme_byte_offset(text: &str, index: usize) -> usize {
    let mut count = 0;
    for (offset, _) in text.grapheme_indices(true) {
        if count == index {
            return offset;
        }
        count += 1;
    }
    assert_eq!(
        count, index,
        "a text selection index lies within the grapheme clusters"
    );
    text.len()
}

fn axis_snap_candidates(
    screens: &[(Rect, ScrollSnapAlign, Edges)],
    horizontal: bool,
    viewport: Rect,
    padding: Edges,
    offset: f32,
    limit: f32,
) -> Vec<f32> {
    let mut candidates = Vec::new();
    for &(rect, align, margin) in screens {
        let (
            align,
            start,
            size,
            margin_start,
            margin_end,
            viewport_start,
            viewport_extent,
            pad_start,
            pad_end,
        ) = if horizontal {
            (
                align.x,
                rect.origin.x,
                rect.size.width,
                margin.left,
                margin.right,
                viewport.origin.x,
                viewport.size.width,
                padding.left,
                padding.right,
            )
        } else {
            (
                align.y,
                rect.origin.y,
                rect.size.height,
                margin.top,
                margin.bottom,
                viewport.origin.y,
                viewport.size.height,
                padding.top,
                padding.bottom,
            )
        };
        if align == SnapAlign::None {
            continue;
        }
        let snap_size = size + margin_start + margin_end;
        if snap_size <= 0.0 {
            continue;
        }
        let content_start = start - margin_start - viewport_start + offset;
        let snapport_size = (viewport_extent - pad_start - pad_end).max(0.0);
        let target = match align {
            SnapAlign::None => continue,
            SnapAlign::Start => content_start - pad_start,
            SnapAlign::Center => {
                content_start + snap_size * 0.5 - (pad_start + snapport_size * 0.5)
            }
            SnapAlign::End => content_start + snap_size - viewport_extent + pad_end,
        }
        .clamp(0.0, limit);
        let visible_start = content_start - target;
        let visible_end = visible_start + snap_size;
        if visible_end > 0.0 && visible_start < viewport_extent {
            candidates.push(target);
        }
    }
    candidates
}

fn select_snap(
    candidates: &[f32],
    current: f32,
    viewport_extent: f32,
    strictness: ScrollSnapStrictness,
) -> Option<f32> {
    let best = candidates
        .iter()
        .copied()
        .min_by(|left, right| (*left - current).abs().total_cmp(&(*right - current).abs()))?;
    match strictness {
        ScrollSnapStrictness::Mandatory => Some(best),
        ScrollSnapStrictness::Proximity => {
            let threshold = (viewport_extent * 0.25).max(24.0);
            ((best - current).abs() <= threshold).then_some(best)
        }
    }
}

fn scrollable_matches(state: &ScrollState, edge: ScrollEdge) -> bool {
    const EPSILON: f32 = 0.01;
    match edge {
        ScrollEdge::Top => state.offset.y > EPSILON,
        ScrollEdge::Bottom => state.offset.y < state.limit.height - EPSILON,
        ScrollEdge::Left => state.offset.x > EPSILON,
        ScrollEdge::Right => state.offset.x < state.limit.width - EPSILON,
    }
}

fn text_style_patch_from_text(patch: &spes_text::TextFormatPatch) -> spes_document::TextStylePatch {
    spes_document::TextStylePatch {
        color: patch.color,
        size: patch.size,
        line_height: patch.line_height,
        family: patch.family.clone(),
        weight: patch.weight,
        style: patch.style.map(|style| match style {
            spes_text::FontStyle::Normal => spes_document::FontStyle::Normal,
            spes_text::FontStyle::Italic => spes_document::FontStyle::Italic,
            spes_text::FontStyle::Oblique => spes_document::FontStyle::Oblique,
        }),
        stretch: patch.stretch.map(|stretch| match stretch {
            spes_text::FontStretch::UltraCondensed => spes_document::FontStretch::UltraCondensed,
            spes_text::FontStretch::ExtraCondensed => spes_document::FontStretch::ExtraCondensed,
            spes_text::FontStretch::Condensed => spes_document::FontStretch::Condensed,
            spes_text::FontStretch::SemiCondensed => spes_document::FontStretch::SemiCondensed,
            spes_text::FontStretch::Normal => spes_document::FontStretch::Normal,
            spes_text::FontStretch::SemiExpanded => spes_document::FontStretch::SemiExpanded,
            spes_text::FontStretch::Expanded => spes_document::FontStretch::Expanded,
            spes_text::FontStretch::ExtraExpanded => spes_document::FontStretch::ExtraExpanded,
            spes_text::FontStretch::UltraExpanded => spes_document::FontStretch::UltraExpanded,
        }),
        features: patch.features.as_ref().map(|features| {
            features
                .iter()
                .map(|feature| spes_document::FontFeature {
                    tag: feature.tag,
                    value: feature.value,
                })
                .collect()
        }),
        variations: patch.variations.as_ref().map(|variations| {
            variations
                .iter()
                .map(|variation| spes_document::FontVariation {
                    tag: variation.tag(),
                    value: variation.value(),
                })
                .collect()
        }),
        decoration: patch
            .decoration
            .map(|decoration| spes_document::TextDecoration {
                underline: match decoration.underline {
                    spes_text::UnderlineStyle::None => spes_document::UnderlineStyle::None,
                    spes_text::UnderlineStyle::Single => spes_document::UnderlineStyle::Single,
                    spes_text::UnderlineStyle::Double => spes_document::UnderlineStyle::Double,
                },
                strikethrough: decoration.strikethrough,
                overline: decoration.overline,
            }),
        decoration_color: patch.decoration_color,
        letter_spacing: patch.letter_spacing,
        word_spacing: patch.word_spacing,
    }
}

fn node_dependencies(node: &spes_document::Node) -> Vec<Path> {
    let mut dependencies = node.dependencies();
    if let Some(source) = node.list_source() {
        dependencies.push(resolve_path(source, node.scope()));
    }
    if let Some(table) = node.table() {
        for column in table.columns() {
            if let Some(filter) = column.filter() {
                dependencies.push(resolve_path(filter, node.scope()));
            }
        }
    }
    dependencies
}

fn text_format_patch(
    patch: &spes_document::TextStylePatch,
    scheme: ColorScheme,
) -> spes_text::TextFormatPatch {
    spes_text::TextFormatPatch {
        family: patch.family.clone(),
        size: patch.size,
        line_height: patch.line_height,
        weight: patch.weight,
        style: patch.style.map(|style| match style {
            spes_document::FontStyle::Normal => spes_text::FontStyle::Normal,
            spes_document::FontStyle::Italic => spes_text::FontStyle::Italic,
            spes_document::FontStyle::Oblique => spes_text::FontStyle::Oblique,
        }),
        stretch: patch.stretch.map(|stretch| match stretch {
            spes_document::FontStretch::UltraCondensed => spes_text::FontStretch::UltraCondensed,
            spes_document::FontStretch::ExtraCondensed => spes_text::FontStretch::ExtraCondensed,
            spes_document::FontStretch::Condensed => spes_text::FontStretch::Condensed,
            spes_document::FontStretch::SemiCondensed => spes_text::FontStretch::SemiCondensed,
            spes_document::FontStretch::Normal => spes_text::FontStretch::Normal,
            spes_document::FontStretch::SemiExpanded => spes_text::FontStretch::SemiExpanded,
            spes_document::FontStretch::Expanded => spes_text::FontStretch::Expanded,
            spes_document::FontStretch::ExtraExpanded => spes_text::FontStretch::ExtraExpanded,
            spes_document::FontStretch::UltraExpanded => spes_text::FontStretch::UltraExpanded,
        }),
        features: patch.features.as_ref().map(|features| {
            features
                .iter()
                .map(|feature| spes_text::FontFeature {
                    tag: feature.tag,
                    value: feature.value,
                })
                .collect()
        }),
        variations: patch.variations.as_ref().map(|variations| {
            variations
                .iter()
                .map(|variation| spes_text::FontVariation::new(variation.tag, variation.value))
                .collect()
        }),
        decoration: patch
            .decoration
            .map(|decoration| spes_text::TextDecoration {
                underline: match decoration.underline {
                    spes_document::UnderlineStyle::None => spes_text::UnderlineStyle::None,
                    spes_document::UnderlineStyle::Single => spes_text::UnderlineStyle::Single,
                    spes_document::UnderlineStyle::Double => spes_text::UnderlineStyle::Double,
                },
                strikethrough: decoration.strikethrough,
                overline: decoration.overline,
            }),
        decoration_color: patch.decoration_color.map(|color| color.resolve(scheme)),
        color: patch.color.map(|color| color.resolve(scheme)),
        letter_spacing: patch.letter_spacing,
        word_spacing: patch.word_spacing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_data::{Path, Value};
    use spes_document::Role;

    const DOCUMENT: &str = r##"
        [data]
        title = "Hello"
        unrelated = 1
        show = true

        [ui]
        name = "root"
        width = "100%"
        height = "100%"
        background = "#101010"

        [[ui.children]]
        name = "title"
        text = "{title}"
        color = "#ffffff"
        font_size = 24

        [[ui.children]]
        name = "button"
        pointer = true
        focusable = true
        role = "button"
        width = 80
        height = 40
        background = "#ff0000"
        position = "absolute"
        left = 10
        top = 10

        [ui.children.states.hover]
        background = "#00ff00"

        [ui.children.states.active]
        background = "#0000ff"

        [ui.children.states.focus]
        border_width = 2
        border_color = "#ffffff"

        [[ui.children]]
        name = "top"
        pointer = true
        visible = "{show}"
        width = 80
        height = 40
        background = "#00ff00"
        position = "absolute"
        left = 50
        top = 20

        [[ui.children]]
        name = "second"
        pointer = true
        focusable = true
        width = 30
        height = 20
        position = "absolute"
        left = 0
        top = 80
        background = "#333333"
        "##;

    #[test]
    fn debug_overlay_renders_updates_and_removes_stats_view() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let generation = ui.generation();
        ui.debug_overlay(Some("frame 1.00 ms"));
        assert!(ui.generation() > generation);
        assert!(!ui.scene().is_empty());
        let generation = ui.generation();
        ui.debug_overlay(Some("frame 1.00 ms"));
        assert_eq!(ui.generation(), generation);
        let generation = ui.generation();
        ui.debug_overlay(Some("frame 2.00 ms"));
        assert!(ui.generation() > generation);
        ui.debug_overlay(None);
        let generation = ui.generation();
        ui.debug_overlay(None);
        assert_eq!(ui.generation(), generation);
    }

    #[test]
    fn resolves_data_and_lays_out() {
        let ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let title = ui.document().find("title").unwrap();
        assert_eq!(ui.resolved(title).unwrap().text.as_deref(), Some("Hello"));
        assert!(!ui.scene().is_empty());
        let root = ui.document().root();
        assert_eq!(
            ui.rect(root).copied(),
            Some(Rect::new(0.0, 0.0, 200.0, 100.0))
        );
        assert_eq!(ui.generation(), 1);
    }

    #[test]
    fn only_rebuilds_for_affected_data_paths() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let title = ui.document().find("title").unwrap();
        ui.store_mut().set(&Path::parse("unrelated"), Value::Int(2));
        ui.update();
        assert_eq!(ui.generation(), 1);
        ui.store_mut()
            .set(&Path::parse("title"), Value::Text("Changed".into()));
        ui.update();
        assert_eq!(ui.generation(), 2);
        assert_eq!(ui.resolved(title).unwrap().text.as_deref(), Some("Changed"));
        ui.store_mut().set(&Path::parse("show"), Value::Bool(false));
        ui.update();
        assert_eq!(ui.generation(), 3);
        let top = ui.document().find("top").unwrap();
        assert!(!ui.resolved(top).unwrap().visible);
        assert_eq!(
            ui.rect(top).copied().map(|rect| rect.size),
            Some(Size::ZERO)
        );
    }

    #[test]
    fn hit_test_respects_order_visibility_and_pointer() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let button = ui.document().find("button").unwrap();
        let top = ui.document().find("top").unwrap();
        let title = ui.document().find("title").unwrap();
        assert_eq!(ui.hit_test(Point::new(60.0, 30.0)), Some(top));
        assert_eq!(ui.hit_test(Point::new(20.0, 20.0)), Some(button));
        assert_eq!(ui.hit_test(Point::new(5.0, 70.0)), None);
        assert!(!ui.document().node(title).style().pointer);
        ui.store_mut().set(&Path::parse("show"), Value::Bool(false));
        ui.update();
        assert_eq!(ui.hit_test(Point::new(60.0, 30.0)), Some(button));
        assert_eq!(ui.pointer_down(Point::new(20.0, 20.0)), Some(button));
        assert_eq!(
            ui.pointer_up(Point::new(20.0, 20.0)),
            Some(UiEvent::Click(button))
        );
        assert_eq!(ui.pointer_down(Point::new(20.0, 20.0)), Some(button));
        assert_eq!(ui.pointer_up(Point::new(5.0, 70.0)), None);
    }

    #[test]
    fn hit_test_respects_overflow_clipping() {
        let source = r##"
            [ui]
            width = 100
            height = 100
            background = "#000000"

            [[ui.children]]
            name = "clipper"
            pointer = true
            width = 50
            height = 50
            overflow = "hidden"

            [[ui.children.children]]
            name = "child"
            pointer = true
            width = 20
            height = 20
            position = "absolute"
            left = 60
            top = 0
            background = "#ffffff"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let clipper = ui.document().find("clipper").unwrap();
        let child = ui.document().find("child").unwrap();
        assert_eq!(ui.hit_test(Point::new(65.0, 10.0)), None);
        assert_eq!(ui.hit_test(Point::new(10.0, 10.0)), Some(clipper));
        assert_ne!(ui.rect(child).unwrap().size, Size::ZERO);
    }

    #[test]
    fn rounded_shapes_and_clips_affect_hit_testing() {
        let source = r##"
            [ui]
            width = 140
            height = 80

            [[ui.children]]
            name = "round"
            pointer = true
            position = "absolute"
            left = 0
            top = 0
            width = 40
            height = 40
            radius = 20
            background = "#ff0000"

            [[ui.children]]
            name = "clip"
            pointer = true
            position = "absolute"
            left = 60
            top = 0
            width = 40
            height = 40
            radius = 20
            overflow = "hidden"

            [[ui.children.children]]
            name = "inner"
            pointer = true
            position = "absolute"
            left = 0
            top = 0
            width = 40
            height = 40
            background = "#00ff00"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(140.0, 80.0));
        let round = ui.document().find("round").unwrap();
        let clip = ui.document().find("clip").unwrap();
        let inner = ui.document().find("inner").unwrap();
        assert_eq!(ui.hit_test(Point::new(20.0, 20.0)), Some(round));
        assert_eq!(ui.hit_test(Point::new(2.0, 2.0)), None);
        assert_eq!(ui.hit_test(Point::new(61.0, 20.0)), Some(inner));
        assert_eq!(ui.hit_test(Point::new(61.0, 2.0)), None);
        assert_eq!(ui.hit_test(Point::new(80.0, 20.0)), Some(inner));
        assert_ne!(ui.hit_test(Point::new(61.0, 20.0)), Some(clip));
    }

    #[test]
    fn transforms_apply_to_inheritance_hit_testing_culling_and_states() {
        let source = r##"
            [data]
            pull = 0

            [ui]
            width = "100%"
            height = "100%"
            background = "#000000"

            [[ui.children]]
            name = "parent"
            position = "absolute"
            left = 20
            top = 20
            width = 100
            height = 80
            translate_x = 30
            scale_x = 2
            scale_y = 2
            background = "#111111"

            [[ui.children.children]]
            name = "child"
            position = "absolute"
            left = 30
            top = 20
            width = 40
            height = 20
            background = "#00ff00"
            pointer = true

            [ui.children.children.states.hover]
            translate_y = 10

            [[ui.children]]
            name = "rotated"
            position = "absolute"
            left = 150
            top = 100
            width = 40
            height = 20
            background = "#0000ff"
            pointer = true
            rotate = 90

            [[ui.children]]
            name = "offscreen"
            position = "absolute"
            left = 300
            top = 0
            width = 40
            height = 40
            background = "#ff0000"
            translate_x = "{pull}"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 160.0));
        let parent = ui.document().find("parent").unwrap();
        let child = ui.document().find("child").unwrap();
        let rotated = ui.document().find("rotated").unwrap();
        let offscreen = ui.document().find("offscreen").unwrap();
        assert_eq!(
            ui.rect(child).copied(),
            Some(Rect::new(50.0, 40.0, 40.0, 20.0))
        );
        assert_eq!(
            ui.bounds(parent).copied(),
            Some(Rect::new(0.0, -20.0, 200.0, 160.0))
        );
        assert_eq!(
            ui.bounds(child).copied(),
            Some(Rect::new(60.0, 20.0, 80.0, 40.0))
        );
        assert_eq!(
            ui.bounds(rotated).copied(),
            Some(Rect::new(160.0, 90.0, 20.0, 40.0))
        );
        assert_eq!(ui.scene().instances().len(), 4);
        assert_eq!(ui.hit_test(Point::new(130.0, 50.0)), Some(child));
        assert_eq!(ui.hit_test(Point::new(50.0, 50.0)), None);
        assert_eq!(ui.hit_test(Point::new(170.0, 95.0)), Some(rotated));
        assert_eq!(ui.hit_test(Point::new(150.0, 110.0)), None);
        ui.pointer_move(Point::new(130.0, 50.0));
        assert_eq!(
            ui.bounds(child).copied(),
            Some(Rect::new(60.0, 40.0, 80.0, 40.0))
        );
        ui.store_mut().set(&Path::parse("pull"), Value::Int(-200));
        ui.update();
        assert_eq!(
            ui.bounds(offscreen).copied(),
            Some(Rect::new(100.0, 0.0, 40.0, 40.0))
        );
        assert_eq!(ui.scene().instances().len(), 5);
    }

    #[test]
    fn transform_origin_skew_and_visual_transitions_complete() {
        let source = r##"
            [ui]
            width = 200
            height = 200
            background = "#000000"

            [[ui.children]]
            name = "card"
            position = "absolute"
            left = 100
            top = 100
            width = 100
            height = 50
            background = "#ffffff"
            pointer = true
            transform_origin_x = 0
            transform_origin_y = 0
            skew_x = 45

            [[ui.children]]
            name = "fx"
            position = "absolute"
            left = 0
            top = 100
            width = 50
            height = 50
            background = "#111111"
            pointer = true
            filter = "brightness(100%)"
            box_shadow = { x = 0, y = 2, blur = 4, spread = 0, color = "#000000ff" }
            backdrop_blur = 0
            backdrop_filter = "grayscale(0)"
            transition = { duration_ms = 100, easing = "linear" }

            [ui.children.states.hover]
            filter = "brightness(0%)"
            box_shadow = { x = 0, y = 6, blur = 8, spread = 0, color = "#00000000" }
            backdrop_blur = 8
            backdrop_filter = "grayscale(1)"
            skew_y = 30
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 200.0));
        let card = ui.document().find("card").unwrap();
        let fx = ui.document().find("fx").unwrap();
        assert_eq!(ui.hit_test(Point::new(220.0, 125.0)), Some(card));
        assert_eq!(ui.hit_test(Point::new(220.0, 175.0)), None);
        assert_eq!(ui.hit_test(Point::new(250.0, 125.0)), None);
        assert!(ui.resolved(fx).unwrap().style.filter.is_identity());
        assert!(ui.resolved(fx).unwrap().style.backdrop_filter.is_identity());
        ui.pointer_move(Point::new(10.0, 110.0));
        assert!(ui.is_animating());
        ui.advance(0.05);
        let mid = &ui.resolved(fx).unwrap().style;
        assert!((mid.filter.rows()[0][0] - 0.5).abs() < 0.02);
        assert!((mid.backdrop_filter.rows()[0][0] - 0.5 * (1.0 + 0.213)).abs() < 0.02);
        assert!((mid.backdrop_blur - 4.0).abs() < 0.1);
        assert!((mid.shadows[0].y - 4.0).abs() < 0.1);
        assert!((mid.shadows[0].color.a - 0.5).abs() < 0.02);
        assert!((mid.skew_y - 15.0).abs() < 0.1);
        assert!(!ui.advance(0.05));
        let end = &ui.resolved(fx).unwrap().style;
        assert!(end.filter.rows()[0][0].abs() < 1e-4);
        assert!((end.backdrop_filter.rows()[0][0] - 0.213).abs() < 1e-4);
        assert_eq!(end.backdrop_blur, 8.0);
        assert_eq!(end.shadows[0].y, 6.0);
        assert_eq!(end.shadows[0].blur, 8.0);
        assert_eq!(end.shadows[0].color.a, 0.0);
        assert_eq!(end.skew_y, 30.0);
    }

    #[test]
    fn viewport_resize_relayouts_percentages() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let root = ui.document().root();
        ui.set_viewport(Size::new(300.0, 150.0));
        ui.update();
        assert_eq!(
            ui.rect(root).copied(),
            Some(Rect::new(0.0, 0.0, 300.0, 150.0))
        );
        assert_eq!(ui.generation(), 2);
    }

    #[test]
    fn state_styles_apply_and_animate() {
        let source = r##"
            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "button"
            pointer = true
            focusable = true
            width = 40
            height = 20
            background = "#000000"
            transition = { duration_ms = 100, easing = "linear" }

            [ui.children.states.hover]
            background = "#ffffff"
            opacity = 0.5
            blur = 4

            [ui.children.states.focus]
            background = "#ff0000"
            width = 60

            [ui.children.states.disabled]
            background = "#00ff00"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let button = ui.document().find("button").unwrap();
        let background = |ui: &Ui| {
            let resolved = ui.resolved(button).unwrap();
            resolved
                .style
                .background
                .solid_color()
                .expect("expected a solid background")
        };
        assert_eq!(background(&ui).to_rgba8()[0], 0);
        ui.pointer_move(Point::new(10.0, 10.0));
        assert!(ui.is_animating());
        ui.advance(0.05);
        let mid = background(&ui).to_rgba8()[0];
        assert!(mid > 20 && mid < 235, "mid frame color {mid}");
        let mid_opacity = ui.resolved(button).unwrap().style.opacity;
        assert!(
            mid_opacity < 1.0 && mid_opacity > 0.4,
            "mid opacity {mid_opacity}"
        );
        assert!(!ui.advance(0.05));
        assert_eq!(background(&ui).to_rgba8()[0], 255);
        assert_eq!(ui.resolved(button).unwrap().style.opacity, 0.5);
        assert_eq!(ui.resolved(button).unwrap().style.blur, 4.0);
        ui.key(KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed));
        assert_eq!(ui.focused(), Some(button));
        assert_eq!(ui.rect(button).unwrap().size.width, 40.0);
        ui.advance(0.05);
        let mid_width = ui.rect(button).unwrap().size.width;
        assert!(
            mid_width > 45.0 && mid_width < 55.0,
            "mid layout width {mid_width}"
        );
        ui.advance(0.05);
        assert_eq!(ui.rect(button).unwrap().size.width, 60.0);
        let focused = background(&ui).to_rgba8();
        assert_eq!(focused[0], 255);
        assert_eq!(focused[1], 0);
    }

    #[test]
    fn spring_transition_settles_on_target() {
        let source = r##"
            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "button"
            pointer = true
            width = 40
            height = 20
            background = "#000000"
            transition = { stiffness = 320, damping = 32, mass = 1 }

            [ui.children.states.hover]
            background = "#ffffff"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let button = ui.document().find("button").unwrap();
        let red = |ui: &Ui| {
            ui.resolved(button)
                .unwrap()
                .style
                .background
                .solid_color()
                .expect("expected a solid background")
                .to_rgba8()[0]
        };
        ui.pointer_move(Point::new(10.0, 10.0));
        assert!(ui.is_animating());
        let mut saw_intermediate = false;
        for _ in 0..240 {
            let still = ui.advance(1.0 / 60.0);
            let value = red(&ui);
            if value > 20 && value < 235 {
                saw_intermediate = true;
            }
            if !still {
                break;
            }
        }
        assert!(saw_intermediate);
        assert!(!ui.is_animating());
        assert_eq!(red(&ui), 255);
    }

    #[test]
    fn disabled_binding_suppresses_interaction_and_applies_state_style() {
        let source = r##"
            [data]
            locked = false

            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "button"
            pointer = true
            disabled = "{locked}"
            width = 50
            height = 20
            background = "#000000"

            [ui.children.states.disabled]
            background = "#808080"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let button = ui.document().find("button").unwrap();
        assert_eq!(ui.hit_test(Point::new(10.0, 10.0)), Some(button));
        assert!(!ui.resolved(button).unwrap().disabled);
        ui.store_mut()
            .set(&Path::parse("locked"), Value::Bool(true));
        ui.update();
        assert!(ui.resolved(button).unwrap().disabled);
        assert_eq!(ui.hit_test(Point::new(10.0, 10.0)), None);
        let button_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id == button)
            .unwrap();
        assert!(button_node.disabled);
        let color = ui
            .resolved(button)
            .unwrap()
            .style
            .background
            .solid_color()
            .expect("expected a solid background");
        assert_eq!(color.to_rgba8()[0], 0x80);
        ui.store_mut()
            .set(&Path::parse("locked"), Value::Bool(false));
        ui.update();
        assert_eq!(ui.hit_test(Point::new(10.0, 10.0)), Some(button));
    }

    #[test]
    fn keyboard_focus_and_activation_flow() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let button = ui.document().find("button").unwrap();
        let second = ui.document().find("second").unwrap();
        let tab = KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed);
        assert_eq!(ui.key(tab), Some(UiEvent::FocusChanged(Some(button))));
        let tab = KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed);
        assert_eq!(ui.key(tab), Some(UiEvent::FocusChanged(Some(second))));
        let backwards =
            KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed).with_modifiers(Modifiers {
                shift: true,
                ..Modifiers::default()
            });
        assert_eq!(ui.key(backwards), Some(UiEvent::FocusChanged(Some(button))));
        let enter_press = KeyInput::new(Key::Named(NamedKey::Enter), KeyState::Pressed);
        assert_eq!(ui.key(enter_press), None);
        let enter_release = KeyInput::new(Key::Named(NamedKey::Enter), KeyState::Released);
        assert_eq!(ui.key(enter_release), Some(UiEvent::Click(button)));
        let escape = KeyInput::new(Key::Named(NamedKey::Escape), KeyState::Pressed);
        assert_eq!(ui.key(escape), Some(UiEvent::FocusChanged(None)));
        assert_eq!(ui.focused(), None);
    }

    #[test]
    fn semantics_expose_roles_labels_and_focus() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let button = ui.document().find("button").unwrap();
        ui.set_focus(Some(button));
        let semantics = ui.semantics();
        let node = semantics
            .nodes
            .iter()
            .find(|node| node.id == button)
            .unwrap();
        assert_eq!(node.role, Role::Button);
        assert!(node.focusable);
        assert!(node.focused);
        assert!(node.clickable);
        assert_eq!(semantics.focus, Some(button.into()));
        let click = ui.semantic_action(button, SemanticAction::Click);
        assert_eq!(click, Some(UiEvent::Click(button)));
        let title = ui.document().find("title").unwrap();
        let title_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == title)
            .unwrap();
        assert_eq!(title_node.label.as_deref(), Some("Hello"));
    }

    #[test]
    fn document_mutations_update_incrementally() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let root = ui.document().root();
        let added = ui.document_mut().add_node(
            root,
            spes_document::Node::new_container(Some("extra".into())).with_style({
                spes_document::Style {
                    position: spes_document::Position::Absolute,
                    inset: spes_document::Insets {
                        left: spes_document::Dimension::Length(120.0),
                        top: spes_document::Dimension::Length(10.0),
                        ..spes_document::Insets::default()
                    },
                    width: spes_document::Dimension::Length(50.0),
                    height: spes_document::Dimension::Length(30.0),
                    pointer: true,
                    ..spes_document::Style::default()
                }
            }),
        );
        ui.update();
        assert_eq!(
            ui.rect(added).copied(),
            Some(Rect::new(120.0, 10.0, 50.0, 30.0))
        );
        assert_eq!(ui.hit_test(Point::new(130.0, 20.0)), Some(added));
        ui.document_mut().remove_node(added);
        ui.update();
        assert_eq!(ui.hit_test(Point::new(130.0, 20.0)), None);
        assert!(ui.rect(added).is_none());
    }

    #[test]
    fn scroll_container_clips_and_settles_with_physics() {
        let source = r##"
            [ui]
            width = 120
            height = 80
            direction = "column"

            [[ui.children]]
            name = "viewport"
            width = 100
            height = 60
            direction = "column"
            overflow = "scroll"
            pointer = true

            [[ui.children.children]]
            name = "content"
            width = 100
            height = 200
            flex_shrink = 0
            pointer = true
            background = "#ffffff"

            [[ui.children.children]]
            name = "tail"
            width = 100
            height = 100
            flex_shrink = 0
            pointer = true
            background = "#000000"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(120.0, 80.0));
        let viewport = ui.document().find("viewport").unwrap();
        let content = ui.document().find("content").unwrap();
        let tail = ui.document().find("tail").unwrap();
        let limit = ui.scroll_limit(viewport).unwrap();
        assert!(
            limit.height > 200.0,
            "scroll limit {limit:?} content {:?} tail {:?}",
            ui.rect(content),
            ui.rect(tail)
        );
        assert_eq!(ui.rect(content).unwrap().origin.y, 0.0);
        assert_eq!(ui.hit_test(Point::new(20.0, 20.0)), Some(content));
        assert_eq!(ui.hit_test(Point::new(20.0, 75.0)), None);
        let before = ui.rect(content).unwrap().origin.y;
        assert!(ui.scroll_at(Point::new(20.0, 20.0), Point::new(0.0, 40.0)));
        assert!(ui.rect(content).unwrap().origin.y < before);
        assert!(ui.advance(1.0 / 60.0));
        assert!(ui.advance(1.0 / 60.0));
        let settled_after = ui.rect(content).unwrap().origin.y;
        for _ in 0..240 {
            if !ui.advance(1.0 / 60.0) {
                break;
            }
        }
        assert!(!ui.is_animating());
        assert!(ui.rect(content).unwrap().origin.y <= settled_after);
        assert_eq!(
            ui.rect(content).unwrap().origin.y,
            -ui.scroll_offset(viewport).unwrap().y
        );
        let clipped = ui.hit_test(Point::new(20.0, 75.0));
        assert_eq!(clipped, None);
        let offset = ui.scroll_offset(viewport).unwrap();
        assert!(ui.scroll_at(Point::new(20.0, 20.0), Point::new(0.0, 1000.0)));
        assert!(ui.scroll_offset(viewport).unwrap().y > limit.height);
        for _ in 0..240 {
            if !ui.advance(1.0 / 30.0) {
                break;
            }
        }
        assert!(
            !ui.is_animating(),
            "scroll state {:?} limit {limit:?}",
            ui.scrolls.get(&viewport)
        );
        assert!((ui.scroll_offset(viewport).unwrap().y - limit.height).abs() < 1.0);
        assert!(ui.scroll_offset(viewport).unwrap().y != offset.y);
        let semantics = ui.semantics();
        let viewport_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == viewport)
            .unwrap();
        assert!(viewport_node.scrollable);
        assert!(viewport_node.scroll_limit.height > 200.0);
        assert!(
            ui.semantic_action(viewport, SemanticAction::ScrollUp)
                .is_none()
        );
        assert!(ui.scroll_offset(viewport).unwrap().y < limit.height);
    }

    #[test]
    fn sticky_nodes_pin_within_scroll_viewport_and_containing_block() {
        let source = r##"
            [ui]
            width = 120
            height = 80
            direction = "column"

            [[ui.children]]
            name = "viewport"
            width = 100
            height = 60
            direction = "column"
            overflow = "scroll"
            pointer = true

            [[ui.children.children]]
            name = "header"
            width = 100
            height = 20
            flex_shrink = 0
            position = "sticky"
            top = 0
            pointer = true
            background = "#ffffff"

            [[ui.children.children]]
            name = "wrapper"
            width = 100
            height = 100
            flex_shrink = 0
            direction = "column"

            [[ui.children.children.children]]
            name = "wrapper_sticky"
            width = 100
            height = 20
            flex_shrink = 0
            position = "sticky"
            top = 0
            pointer = true

            [[ui.children.children.children]]
            name = "wrapper_body"
            width = 100
            height = 80
            flex_shrink = 0

            [[ui.children.children]]
            name = "tail"
            width = 100
            height = 100
            flex_shrink = 0
            "##;
        let mut ui = Ui::from_toml(source, Size::new(120.0, 80.0));
        let viewport = ui.document().find("viewport").unwrap();
        let header = ui.document().find("header").unwrap();
        let wrapper = ui.document().find("wrapper").unwrap();
        let wrapper_sticky = ui.document().find("wrapper_sticky").unwrap();
        let tail = ui.document().find("tail").unwrap();
        assert_eq!(ui.rect(header).unwrap().origin.y, 0.0);
        assert_eq!(ui.rect(wrapper_sticky).unwrap().origin.y, 20.0);
        assert_eq!(ui.rect(tail).unwrap().origin.y, 120.0);

        assert!(ui.scroll_to(viewport, Point::new(0.0, 50.0)));
        assert_eq!(ui.rect(header).unwrap().origin.y, 0.0);
        assert_eq!(ui.rect(wrapper).unwrap().origin.y, -30.0);
        assert_eq!(ui.rect(wrapper_sticky).unwrap().origin.y, 0.0);
        assert_eq!(ui.rect(tail).unwrap().origin.y, 70.0);

        assert!(ui.scroll_to(viewport, Point::new(0.0, 110.0)));
        assert_eq!(ui.rect(header).unwrap().origin.y, 0.0);
        assert_eq!(ui.rect(wrapper).unwrap().origin.y, -90.0);
        assert_eq!(ui.rect(wrapper_sticky).unwrap().origin.y, -10.0);
        assert_eq!(ui.rect(tail).unwrap().origin.y, 10.0);
        assert_eq!(ui.hit_test(Point::new(50.0, 15.0)), Some(header));

        assert!(ui.scroll_to(viewport, Point::new(0.0, 160.0)));
        assert_eq!(ui.rect(header).unwrap().origin.y, 0.0);
        assert_eq!(ui.rect(wrapper).unwrap().origin.y, -140.0);
        assert_eq!(ui.rect(wrapper_sticky).unwrap().origin.y, -60.0);
        assert_eq!(ui.rect(tail).unwrap().origin.y, -40.0);
    }

    #[test]
    fn sticky_horizontal_pins_inside_row_viewport() {
        let source = r##"
            [ui]
            width = 100
            height = 40

            [[ui.children]]
            name = "viewport"
            width = 60
            height = 40
            overflow = "scroll"

            [[ui.children.children]]
            name = "leading"
            width = 20
            height = 40
            flex_shrink = 0
            position = "sticky"
            left = 0

            [[ui.children.children]]
            name = "trailing"
            width = 140
            height = 40
            flex_shrink = 0
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 40.0));
        let viewport = ui.document().find("viewport").unwrap();
        let leading = ui.document().find("leading").unwrap();
        let trailing = ui.document().find("trailing").unwrap();
        assert_eq!(ui.rect(leading).unwrap().origin.x, 0.0);
        assert_eq!(ui.rect(trailing).unwrap().origin.x, 20.0);
        assert!(ui.scroll_to(viewport, Point::new(50.0, 0.0)));
        assert_eq!(ui.rect(leading).unwrap().origin.x, 0.0);
        assert_eq!(ui.rect(trailing).unwrap().origin.x, -30.0);
    }

    #[test]
    fn scroll_snap_settles_to_aligned_targets_with_padding_and_margins() {
        let source = r##"
            [ui]
            width = 120
            height = 100
            direction = "column"

            [[ui.children]]
            name = "viewport"
            width = 100
            height = 100
            direction = "column"
            overflow = "scroll"
            scroll_snap_type = "y mandatory"
            scroll_padding = 10
            pointer = true

            [[ui.children.children]]
            name = "first"
            width = 100
            height = 100
            flex_shrink = 0
            scroll_snap_align = "start"

            [[ui.children.children]]
            name = "second"
            width = 100
            height = 100
            flex_shrink = 0
            scroll_snap_align = "start"
            scroll_margin = { top = 10 }

            [[ui.children.children]]
            name = "third"
            width = 100
            height = 100
            flex_shrink = 0
            scroll_snap_align = "start"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(120.0, 100.0));
        let viewport = ui.document().find("viewport").unwrap();
        assert_eq!(ui.scroll_limit(viewport).unwrap().height, 200.0);
        assert!(ui.scroll_to(viewport, Point::new(0.0, 60.0)));
        for _ in 0..600 {
            if !ui.advance(1.0 / 60.0) {
                break;
            }
        }
        assert!(!ui.is_animating());
        let offset = ui.scroll_offset(viewport).unwrap().y;
        assert!((offset - 80.0).abs() < 0.01, "snap offset {offset}");

        ui.set_reduce_motion(true);
        assert!(ui.scroll_to(viewport, Point::new(0.0, 60.0)));
        assert!((ui.scroll_offset(viewport).unwrap().y - 80.0).abs() < 0.01);
        assert!(!ui.is_animating());

        ui.set_reduce_motion(false);
        ui.scroll_to(viewport, Point::ZERO);
        assert!(ui.scroll_at(Point::new(50.0, 50.0), Point::new(0.0, 120.0)));
        for _ in 0..600 {
            if !ui.advance(1.0 / 60.0) {
                break;
            }
        }
        assert!(!ui.is_animating());
        let wheel_offset = ui.scroll_offset(viewport).unwrap().y;
        assert!(
            [0.0, 80.0, 190.0]
                .iter()
                .any(|target| (wheel_offset - target).abs() < 0.01),
            "wheel snap offset {wheel_offset}"
        );
    }

    #[test]
    fn proximity_and_center_snap_respect_threshold_and_axis() {
        let vertical = r##"
            [ui]
            width = 120
            height = 100
            direction = "column"

            [[ui.children]]
            name = "viewport"
            width = 100
            height = 100
            direction = "column"
            overflow = "scroll"
            scroll_snap_type = "y proximity"
            pointer = true

            [[ui.children.children]]
            name = "first"
            width = 100
            height = 100
            flex_shrink = 0
            scroll_snap_align = "start"

            [[ui.children.children]]
            name = "second"
            width = 100
            height = 100
            flex_shrink = 0
            scroll_snap_align = "start"

            [[ui.children.children]]
            name = "third"
            width = 100
            height = 100
            flex_shrink = 0
            scroll_snap_align = "start"
            "##;
        let mut ui = Ui::from_toml(vertical, Size::new(120.0, 100.0));
        let viewport = ui.document().find("viewport").unwrap();
        assert!(ui.scroll_to(viewport, Point::new(0.0, 165.0)));
        assert!(!ui.advance(1.0 / 60.0));
        assert!((ui.scroll_offset(viewport).unwrap().y - 165.0).abs() < 0.01);
        assert!(ui.scroll_to(viewport, Point::new(0.0, 180.0)));
        for _ in 0..600 {
            if !ui.advance(1.0 / 60.0) {
                break;
            }
        }
        assert!((ui.scroll_offset(viewport).unwrap().y - 200.0).abs() < 0.01);

        let horizontal = r##"
            [ui]
            width = 100
            height = 40

            [[ui.children]]
            name = "viewport"
            width = 100
            height = 40
            gap = 20
            overflow = "scroll"
            scroll_snap_type = "x mandatory"
            pointer = true

            [[ui.children.children]]
            name = "first"
            width = 80
            height = 40
            flex_shrink = 0
            scroll_snap_align = "center"

            [[ui.children.children]]
            name = "second"
            width = 80
            height = 40
            flex_shrink = 0
            scroll_snap_align = "center"

            [[ui.children.children]]
            name = "third"
            width = 80
            height = 40
            flex_shrink = 0
            scroll_snap_align = "center"
            "##;
        let mut ui = Ui::from_toml(horizontal, Size::new(100.0, 40.0));
        let viewport = ui.document().find("viewport").unwrap();
        let second = ui.document().find("second").unwrap();
        assert!(ui.scroll_to(viewport, Point::new(50.0, 0.0)));
        for _ in 0..600 {
            if !ui.advance(1.0 / 60.0) {
                break;
            }
        }
        let offset = ui.scroll_offset(viewport).unwrap();
        assert_eq!(offset.x, 90.0);
        assert_eq!(offset.y, 0.0);
        let rect = *ui.rect(second).unwrap();
        assert_eq!(rect.origin.x, 10.0);
    }

    #[test]
    fn focus_scrolls_into_view_and_directional_navigation_moves() {
        let source = r##"
            [ui]
            width = 120
            height = 80
            direction = "column"

            [[ui.children]]
            name = "viewport"
            width = 100
            height = 60
            direction = "column"
            overflow = "scroll"

            [[ui.children.children]]
            name = "first"
            width = 100
            height = 40
            flex_shrink = 0
            focusable = true
            pointer = true

            [[ui.children.children]]
            name = "second"
            width = 100
            height = 40
            flex_shrink = 0
            focusable = true
            pointer = true
            "##;
        let mut ui = Ui::from_toml(source, Size::new(120.0, 80.0));
        let viewport = ui.document().find("viewport").unwrap();
        let first = ui.document().find("first").unwrap();
        let second = ui.document().find("second").unwrap();
        ui.set_focus(Some(first));
        let down = KeyInput::new(Key::Named(NamedKey::ArrowDown), KeyState::Pressed);
        assert_eq!(ui.key(down), Some(UiEvent::FocusChanged(Some(second))));
        assert!(ui.scroll_offset(viewport).unwrap().y > 0.0);
        let right = KeyInput::new(Key::Named(NamedKey::ArrowRight), KeyState::Pressed);
        assert!(matches!(ui.key(right), Some(UiEvent::UnhandledKey(_))));
        assert_eq!(ui.focused(), Some(second));
    }

    #[test]
    fn text_input_styles_selection_ranges_and_preserves_rich_spans() {
        let source = r##"
            [data]
            name = "Hello world"

            [ui]
            width = 240
            height = 120

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{name}"
            width = 180
            height = 30
            position = "absolute"
            left = 10
            top = 10
            color = "#ffffff"
            font_size = 18
            background = "#000000"
            pointer = true
            focusable = true
            "##;
        let mut ui = Ui::from_toml(source, Size::new(240.0, 120.0));
        let field = ui.document().find("field").unwrap();
        ui.set_focus(Some(field));
        assert!(ui.select_all());
        let accent = spes_color::Color::from_hex("#ff0000");
        assert!(ui.style_selection(spes_document::TextStylePatch {
            color: Some(accent),
            weight: Some(700),
            variations: Some(vec![spes_document::FontVariation {
                tag: *b"GRAD",
                value: 40.0,
            }]),
            ..spes_document::TextStylePatch::default()
        }));
        let spans = ui.selected_spans().unwrap();
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].0, "Hello world");
        assert_eq!(spans[0].1.weight, 700);
        assert_eq!(spans[0].1.color, Some(accent));
        assert_eq!(
            spans[0].1.variations,
            vec![spes_text::FontVariation::new(*b"GRAD", 40.0)]
        );
        assert!(!ui.scene().is_empty());
        assert!(ui.select_all());
        let ctrl_b = KeyInput::new(Key::Character("b".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        assert_eq!(ui.key(ctrl_b), None);
        let spans = ui.selected_spans().unwrap();
        assert_eq!(spans[0].1.weight, 400);
        ui.select_all();
        let ctrl_u = KeyInput::new(Key::Character("u".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        assert_eq!(ui.key(ctrl_u), None);
        let spans = ui.selected_spans().unwrap();
        assert_eq!(
            spans[0].1.decoration.underline,
            spes_text::UnderlineStyle::Single
        );
        assert!(!ui.scene().is_empty());
    }

    #[test]
    fn text_input_edits_store_with_selection_ime_and_clipboard() {
        let source = r##"
            [data]
            name = "Ada"

            [ui]
            width = 200
            height = 100

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{name}"
            width = 120
            height = 30
            position = "absolute"
            left = 10
            top = 10
            color = "#ffffff"
            font_size = 18
            background = "#000000"
            pointer = true
            focusable = true
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 100.0));
        let field = ui.document().find("field").unwrap();
        assert_eq!(ui.hit_test(Point::new(20.0, 20.0)), Some(field));
        assert_eq!(ui.pointer_down(Point::new(20.0, 20.0)), Some(field));
        assert_eq!(ui.focused(), Some(field));
        assert!(ui.wants_ime());
        let area = ui.ime_cursor_area().expect("caret area exists");
        assert!(area.size.width > 0.0 && area.size.height > 0.0);
        ui.pointer_up(Point::new(20.0, 20.0));
        let end = KeyInput::new(Key::Named(NamedKey::End), KeyState::Pressed);
        assert_eq!(ui.key(end), None);
        let character = KeyInput::new(Key::Character("!".into()), KeyState::Pressed);
        assert_eq!(ui.key(character), None);
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Ada!");
        assert_eq!(ui.resolved(field).unwrap().text.as_deref(), Some("Ada!"));
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::TextChanged { node, text } if *node == field && text == "Ada!"
        )));
        let select_all = KeyInput::new(Key::Character("a".into()), KeyState::Pressed)
            .with_modifiers(Modifiers {
                control: true,
                ..Modifiers::default()
            });
        assert_eq!(ui.key(select_all), None);
        assert_eq!(ui.copy_selection().as_deref(), Some("Ada!"));
        assert_eq!(ui.cut_selection().as_deref(), Some("Ada!"));
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "");
        assert!(ui.paste_text("Hi"));
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Hi");
        let preedit = ImeEvent::Preedit {
            text: "ni".into(),
            cursor: Some((2, 2)),
        };
        assert_eq!(ui.ime(preedit.clone()), UiEvent::Ime(preedit));
        assert_eq!(ui.ime_preedit().map(|(text, _)| text), Some("ni"));
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Hi");
        let commit = ImeEvent::Commit("你".into());
        assert_eq!(ui.ime(commit.clone()), UiEvent::Ime(commit));
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Hi你");
        assert_eq!(ui.ime_preedit(), None);
        ui.set_focus(Some(field));
        let semantics = ui.semantics();
        let node = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        assert_eq!(node.value.as_deref(), Some("Hi你"));
        assert!(node.editable);
        assert_eq!(
            ui.semantic_action(field, SemanticAction::SetValue("Reset".into())),
            Some(UiEvent::TextChanged {
                node: field,
                text: "Reset".into()
            })
        );
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Reset");
        assert!(!ui.scene().is_empty());
        ui.set_focus(Some(field));
        assert!(ui.select_all());
        let preedit = ImeEvent::Preedit {
            text: "世界".into(),
            cursor: Some((3, 3)),
        };
        ui.ime(preedit);
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Reset");
        let commit = ImeEvent::Commit("世界!".into());
        ui.ime(commit);
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "世界!");
        assert_eq!(ui.ime_preedit(), None);
    }

    #[test]
    fn password_input_masks_presentation_semantics_and_clipboard() {
        let source = r##"
            [data]
            secret = "Ada Lovelace"

            [ui]
            width = 220
            height = 80

            [[ui.children]]
            name = "password"
            role = "password_input"
            text = "{secret}"
            width = 180
            height = 30
            position = "absolute"
            left = 10
            top = 10
            color = "#ffffff"
            font_size = 18
            background = "#000000"
            pointer = true
            focusable = true
            "##;
        let mut ui = Ui::from_toml(source, Size::new(220.0, 80.0));
        let field = ui.document().find("password").unwrap();
        assert_eq!(
            ui.document().node(field).role(),
            spes_document::Role::PasswordInput
        );
        let glyphs = ui
            .scene()
            .instances()
            .iter()
            .filter(|instance| instance.kind == spes_paint::KIND_GLYPH)
            .count();
        assert!(glyphs > 0);
        let masked_glyphs = |secret: &str| -> Vec<[f32; 4]> {
            let source = source.replace("Ada Lovelace", secret);
            let rendered = Ui::from_toml(&source, Size::new(220.0, 80.0));
            rendered
                .scene()
                .instances()
                .iter()
                .filter(|instance| instance.kind == spes_paint::KIND_GLYPH)
                .map(|instance| instance.rect)
                .collect()
        };
        let narrow = masked_glyphs("iiii");
        assert_eq!(narrow.len(), 4);
        assert_eq!(narrow, masked_glyphs("WWWW"));
        ui.set_focus(Some(field));
        let masked = "•".repeat(12);
        let semantics = ui.semantics();
        let node = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        assert_eq!(node.role, spes_document::Role::PasswordInput);
        assert_eq!(node.value.as_deref(), Some(masked.as_str()));
        let joined: String = node
            .text_runs
            .iter()
            .map(|run| run.value.as_str())
            .collect();
        assert_eq!(joined, masked);
        assert!(
            node.text_runs
                .iter()
                .all(|run| run.value.chars().all(|character| character == '•'))
        );
        assert_eq!(
            node.text_selection,
            Some(SemanticsTextSelection {
                anchor: 36,
                focus: 36
            })
        );
        assert!(ui.select_all());
        assert_eq!(ui.copy_selection(), None);
        assert_eq!(ui.cut_selection(), None);
        assert_eq!(ui.selection_transfer(), None);
        assert_eq!(ui.selected_spans(), None);
        assert_eq!(
            ui.store().expect(&Path::parse("secret")).as_text(),
            "Ada Lovelace"
        );
        ui.semantic_action(
            field,
            SemanticAction::SetTextSelection {
                anchor: 2,
                focus: 5,
            },
        );
        let semantics = ui.semantics();
        let node = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        assert_eq!(
            node.text_selection,
            Some(SemanticsTextSelection {
                anchor: 6,
                focus: 15
            })
        );
        assert_eq!(
            ui.semantic_action(field, SemanticAction::ReplaceSelectedText("X".into())),
            Some(UiEvent::TextChanged {
                node: field,
                text: "AdXovelace".into()
            })
        );
        assert_eq!(
            ui.store().expect(&Path::parse("secret")).as_text(),
            "AdXovelace"
        );
        assert_eq!(
            ui.semantic_action(field, SemanticAction::SetValue("Pässwörd".into())),
            Some(UiEvent::TextChanged {
                node: field,
                text: "Pässwörd".into()
            })
        );
        let semantics = ui.semantics();
        let node = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        let next_masked = "•".repeat("Pässwörd".chars().count());
        assert_eq!(node.value.as_deref(), Some(next_masked.as_str()));
        assert!(
            ui.paste_transfer(&spes_transfer::TransferData::from_rich(
                &spes_data::RichText::new(
                    "!",
                    vec![spes_data::RichTextSpan::new(
                        0,
                        1,
                        std::collections::BTreeMap::from([(
                            "color".to_string(),
                            spes_data::Value::Text("#ff0000".into())
                        )])
                    )]
                )
            ))
            .unwrap()
        );
        let value = ui.store().expect(&Path::parse("secret"));
        assert_eq!(value.as_text(), "Pässwörd!");
        assert!(value.as_rich_text().spans().is_empty());
    }

    #[test]
    fn border_edges_and_colors_parse_into_paint_instances() {
        let source = r##"
            [ui]
            width = 160
            height = 80

            [[ui.children]]
            name = "box"
            position = "absolute"
            left = 10
            top = 10
            width = 60
            height = 44
            background = "#808080"
            border_width = { top = 4, right = 3, bottom = 2, left = 1 }
            border_color = ["#ff0000", "#00ff00", "#0000ff", "#ffffff"]

            [[ui.children]]
            name = "pair"
            position = "absolute"
            left = 90
            top = 10
            width = 40
            height = 30
            border_width = [5, 1]
            border_color = ["#112233", "#445566"]
            "##;
        let ui = Ui::from_toml(source, Size::new(160.0, 80.0));
        let box_id = ui.document().find("box").unwrap();
        let resolved = ui.resolved(box_id).unwrap();
        assert_eq!(
            resolved.style.border_width,
            spes_geometry::Edges::new(4.0, 3.0, 2.0, 1.0)
        );
        assert_eq!(
            resolved.style.border_color.top,
            spes_color::Color::from_hex("#ff0000")
        );
        assert_eq!(
            resolved.style.border_color.right,
            spes_color::Color::from_hex("#00ff00")
        );
        assert_eq!(
            resolved.style.border_color.bottom,
            spes_color::Color::from_hex("#0000ff")
        );
        assert_eq!(
            resolved.style.border_color.left,
            spes_color::Color::from_hex("#ffffff")
        );
        let pair_id = ui.document().find("pair").unwrap();
        let pair = ui.resolved(pair_id).unwrap();
        assert_eq!(
            pair.style.border_width,
            spes_geometry::Edges::new(5.0, 1.0, 5.0, 1.0)
        );
        assert_eq!(pair.style.border_color.top, pair.style.border_color.bottom);
        assert_eq!(pair.style.border_color.left, pair.style.border_color.right);
        assert_eq!(
            pair.style.border_color.top,
            spes_color::Color::from_hex("#112233")
        );
        assert_eq!(
            pair.style.border_color.right,
            spes_color::Color::from_hex("#445566")
        );
        let instance = ui
            .scene()
            .instances()
            .iter()
            .find(|instance| instance.rect == [10.0, 10.0, 60.0, 44.0])
            .expect("the bordered box paints");
        assert_eq!(instance.border_widths, [4.0, 3.0, 2.0, 1.0]);
        let linear = |hex: &str| {
            let [red, green, blue] = spes_color::Color::from_hex(hex).linear_rgb();
            [red, green, blue, 1.0]
        };
        assert_eq!(instance.border_top, linear("#ff0000"));
        assert_eq!(instance.border_right, linear("#00ff00"));
        assert_eq!(instance.border_bottom, linear("#0000ff"));
        assert_eq!(instance.border_left, linear("#ffffff"));
    }

    #[test]
    fn declarative_actions_and_shortcut_routing() {
        let source = r##"
            [data]
            count = 0
            name = "Ada"
            open = true

            [actions.increment]
            add = { path = "count", by = 1 }

            [actions.rename]
            set = { path = "name", value = "Grace" }

            [actions.close]
            toggle = "open"

            [actions.multi]
            ops = [
                { toggle = "open" },
                { add = { path = "count", by = 2 } },
            ]

            [keymap]
            "ctrl+s" = "increment"
            "ctrl+e" = "close"

            [ui]
            width = "100%"
            height = "100%"

            [[ui.children]]
            name = "panel"
            visible = "{open}"
            position = "absolute"
            left = 0
            top = 0
            width = 50
            height = 20
            background = "#ffffff"

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{name}"
            pointer = true
            focusable = true
            position = "absolute"
            left = 10
            top = 30
            width = 120
            height = 30
            background = "#000000"
            color = "#ffffff"

            [[ui.children]]
            name = "button"
            pointer = true
            focusable = true
            position = "absolute"
            left = 10
            top = 70
            width = 60
            height = 30
            on_click = "increment"
            keys = { "ctrl+s" = "rename" }
            background = "#222222"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 120.0));
        let field = ui.document().find("field").unwrap();
        let button = ui.document().find("button").unwrap();
        let panel = ui.document().find("panel").unwrap();
        let ctrl_s = KeyInput::new(Key::Character("s".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        ui.set_focus(Some(field));
        assert!(ui.is_editing());
        let typed = KeyInput::new(Key::Character("!".into()), KeyState::Pressed);
        assert_eq!(ui.key(typed), None);
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Ada!");
        assert_eq!(ui.key(ctrl_s.clone()), None);
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 1);
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Ada!");
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Action { name, target } if name == "increment" && *target == Some(field)
        )));
        ui.set_focus(Some(button));
        assert_eq!(ui.key(ctrl_s.clone()), None);
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Grace");
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 1);
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Action { name, target } if name == "rename" && *target == Some(button)
        )));
        assert_eq!(ui.key(ctrl_s.repeat(true)), None);
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 1);
        let ctrl_e = KeyInput::new(Key::Character("e".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        assert_eq!(ui.key(ctrl_e), None);
        assert!(!ui.resolved(panel).unwrap().visible);
        ui.set_focus(Some(button));
        let escape = KeyInput::new(Key::Named(NamedKey::Escape), KeyState::Pressed);
        assert_eq!(ui.key(escape), Some(UiEvent::FocusChanged(None)));
        let unhandled = KeyInput::new(Key::Character("q".into()), KeyState::Pressed);
        assert_eq!(
            ui.key(unhandled.clone()),
            Some(UiEvent::UnhandledKey(unhandled.clone()))
        );
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Character("q".into()),
                KeyState::Released
            )),
            None
        );
        let center = Point::new(
            ui.rect(button).unwrap().origin.x + 10.0,
            ui.rect(button).unwrap().origin.y + 10.0,
        );
        assert_eq!(ui.pointer_down(center), Some(button));
        assert_eq!(ui.pointer_up(center), Some(UiEvent::Click(button)));
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 2);
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Action { name, target } if name == "increment" && *target == Some(button)
        )));
        ui.set_focus(Some(button));
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::Enter),
                KeyState::Pressed
            )),
            None
        );
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::Enter),
                KeyState::Released
            )),
            Some(UiEvent::Click(button))
        );
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 3);
        let clicked = ui.semantic_action(button, SemanticAction::Click);
        assert_eq!(clicked, Some(UiEvent::Click(button)));
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 4);
        assert!(ui.invoke_action("multi", None));
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 6);
        assert!(ui.store().expect(&Path::parse("open")).as_bool());
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Action { name, target } if name == "multi" && target.is_none()
        )));
    }

    #[test]
    fn virtualized_list_mounts_recycles_and_binds_item_actions() {
        let mut source = String::from(
            r##"
            [data]
            selected = -1

            [actions.select]
            set = { path = "selected", value = "{item.id}" }

            [ui]
            width = "100%"
            height = "100%"

            [[ui.children]]
            name = "list"
            direction = "column"
            width = 200
            height = 200
            overflow = "scroll"
            for_each = "items"
            item_extent = 40

            [[ui.children.children]]
            pointer = true
            focusable = true
            role = "list_item"
            on_click = "select"
            background = "#222222"

            [[ui.children.children.children]]
            text = "{item.title} #{index}"
            pointer = true
            color = "#ffffff"
            "##,
        );
        for index in 0..1000 {
            source.push_str(&format!(
                "\n[[data.items]]\nid = {index}\ntitle = \"Item {index}\"\n"
            ));
        }
        let mut ui = Ui::from_toml(&source, Size::new(200.0, 200.0));
        let list = ui.document().find("list").unwrap();
        let content = ui.document().list_content(list).unwrap();
        let slots = ui.document().node(content).children().to_vec();
        assert_eq!(slots.len(), 5);
        assert!(ui.document().preorder().len() < 30);
        let text_of = |ui: &Ui, root: NodeId| {
            ui.document()
                .subtree(root)
                .into_iter()
                .filter_map(|id| ui.resolved(id).and_then(|resolved| resolved.text.clone()))
                .collect::<Vec<_>>()
                .join("|")
        };
        assert_eq!(text_of(&ui, slots[0]), "Item 0 #0");
        assert_eq!(text_of(&ui, slots[4]), "Item 4 #4");
        let original_roots: HashSet<NodeId> = slots.iter().copied().collect();
        assert!(ui.scroll_to(list, Point::new(0.0, 4000.0)));
        let slots = ui.document().node(content).children().to_vec();
        assert_eq!(slots.len(), 5);
        let recycled_roots: HashSet<NodeId> = slots.iter().copied().collect();
        assert_eq!(original_roots, recycled_roots);
        for (index, root) in (100..105).zip(slots.iter()) {
            assert_eq!(ui.document().node(*root).scope().unwrap().index(), index);
            assert_eq!(text_of(&ui, *root), format!("Item {index} #{index}"));
        }
        let target = slots[2];
        let rect = *ui.rect(target).unwrap();
        let point = Point::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height * 0.5,
        );
        let hit = ui.pointer_down(point).unwrap();
        assert_eq!(ui.pointer_up(point), Some(UiEvent::Click(hit)));
        assert_eq!(ui.store().expect(&Path::parse("selected")).as_int(), 102);
        assert_eq!(ui.document().node(hit).scope().unwrap().index(), 102);
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Action { name, target: Some(target) } if name == "select" && *target == hit
        )));
        ui.store_mut().set(
            &Path::parse("items.102.title"),
            Value::Text("Edited".into()),
        );
        ui.update();
        let edited = ui.document().node(content).children()[2];
        assert_eq!(text_of(&ui, edited), "Edited #102");
        let small = Value::parse_toml(
            r#"items = [{ id = 7, title = "Seven" }, { id = 8, title = "Eight" }]"#,
        )
        .as_table()
        .get("items")
        .unwrap()
        .clone();
        ui.store_mut().set(&Path::parse("items"), small);
        ui.update();
        let slots = ui.document().node(content).children().to_vec();
        assert_eq!(slots.len(), 2);
        assert_eq!(
            ui.document().node(content).style().height,
            spes_document::Dimension::Length(80.0)
        );
        assert_eq!(ui.scroll_offset(list).unwrap().y, 0.0);
        assert_eq!(text_of(&ui, slots[0]), "Seven #0");
        assert_eq!(text_of(&ui, slots[1]), "Eight #1");
        assert!(ui.document().preorder().len() < 10);
        assert!(!ui.scene().is_empty());
    }

    #[test]
    fn variable_height_list_measures_keys_anchors_and_recycles() {
        let mut source = String::from(
            r##"
            [data]
            items = []

            [ui]
            width = 140
            height = 100

            [[ui.children]]
            name = "list"
            direction = "column"
            width = 140
            height = 100
            overflow = "scroll"
            for_each = "items"
            item_key = "id"

            [[ui.children.children]]
            width = "100%"
            direction = "column"
            padding = 2

            [[ui.children.children.children]]
            width = "100%"
            text = "{item.title}"
            font_size = 16
            line_height = 20
            color = "#ffffff"
            "##,
        );
        source = source.replace(
            "items = []",
            &format!(
                "items = [{}]",
                (0..30)
                    .map(|index| {
                        let title = if index % 3 == 0 {
                            "A fairly long title that wraps across multiple lines inside the list row"
                        } else {
                            "Short"
                        };
                        format!("{{ id = {}, title = \"{title}\" }}", 100 + index)
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
        let mut ui = Ui::from_toml(&source, Size::new(140.0, 100.0));
        let list = ui.document().find("list").unwrap();
        let content = ui.document().list_content(list).unwrap();
        let initial_slots = ui.document().node(content).children().to_vec();
        assert!(
            initial_slots.len() >= 2,
            "initial slots {}",
            initial_slots.len()
        );
        let heights: Vec<f32> = initial_slots
            .iter()
            .map(|root| ui.rect(*root).unwrap().size.height)
            .collect();
        assert!(
            heights.iter().any(|height| *height > 40.0),
            "heights {heights:?}"
        );
        assert!(
            heights.iter().any(|height| *height < 36.0),
            "heights {heights:?}"
        );
        assert!(ui.document().preorder().len() < 30);
        assert!(ui.scroll_to(list, Point::new(0.0, 160.0)));
        let slots = ui.document().node(content).children().to_vec();
        assert!(slots.iter().any(|root| {
            ui.resolved(*root).is_some() && ui.document().node(*root).scope().unwrap().index() >= 3
        }));
        let anchor_root = slots
            .iter()
            .copied()
            .find(|root| {
                let rect = ui.rect(*root).unwrap();
                let list_rect = ui.rect(list).unwrap();
                rect.bottom() > list_rect.origin.y && rect.origin.y >= list_rect.origin.y
            })
            .expect("a visible anchor row exists");
        let anchor_index = ui.document().node(anchor_root).scope().unwrap().index();
        let anchor_text = ui
            .document()
            .subtree(anchor_root)
            .into_iter()
            .find_map(|id| ui.resolved(id).and_then(|node| node.text.clone()));
        let anchor_y = ui.rect(anchor_root).unwrap().origin.y;
        let offset_before = ui.scroll_offset(list).unwrap().y;
        let existing = ui.store().expect(&Path::parse("items")).clone();
        let mut list_values = existing.as_list().to_vec();
        list_values.insert(
            0,
            Value::Table(
                [
                    ("id".to_string(), Value::Int(1)),
                    (
                        "title".to_string(),
                        Value::Text("Inserted before the anchor".into()),
                    ),
                ]
                .into_iter()
                .collect(),
            ),
        );
        ui.store_mut()
            .set(&Path::parse("items"), Value::List(list_values));
        ui.update();
        let offset_after_insert = ui.scroll_offset(list).unwrap().y;
        assert!(offset_after_insert > offset_before);
        let shifted_root = (0..4)
            .filter_map(|offset| {
                let root = *ui.document().node(content).children().get(offset)?;
                let index = ui.document().node(root).scope().unwrap().index();
                (index == anchor_index + 1).then_some(root)
            })
            .next()
            .expect("the anchor row remains mounted after insertion");
        assert_eq!(
            ui.document()
                .subtree(shifted_root)
                .into_iter()
                .find_map(|id| ui.resolved(id).and_then(|node| node.text.clone())),
            anchor_text
        );
        assert!(
            (ui.rect(shifted_root).unwrap().origin.y - anchor_y).abs() < 1.0,
            "anchor moved from {anchor_y} to {}",
            ui.rect(shifted_root).unwrap().origin.y
        );
        let mut list_values = ui.store().expect(&Path::parse("items")).as_list().to_vec();
        list_values.remove(0);
        ui.store_mut()
            .set(&Path::parse("items"), Value::List(list_values));
        ui.update();
        assert!(
            (ui.scroll_offset(list).unwrap().y - offset_before).abs() < 1.0,
            "offset returns to the anchored position"
        );
        let small: Value = Value::parse_toml("items = [{ id = 1, title = \"Only\" }]")
            .as_table()
            .get("items")
            .unwrap()
            .clone();
        ui.store_mut().set(&Path::parse("items"), small.clone());
        ui.update();
        assert_eq!(ui.document().node(content).children().len(), 1);
        assert_eq!(ui.scroll_offset(list).unwrap().y, 0.0);
        ui.store_mut().set(&Path::parse("items"), existing);
        ui.update();
        let slots = ui.document().node(content).children().to_vec();
        assert!(slots.len() >= 2);
        assert!(ui.document().preorder().len() < 30);
        assert!(!ui.scene().is_empty());
        let tall = slots[0];
        assert!(ui.rect(tall).unwrap().size.height > 40.0);
        ui.store_mut()
            .set(&Path::parse("items.0.title"), Value::Text("Short".into()));
        ui.update();
        let slots = ui.document().node(content).children().to_vec();
        assert!(ui.rect(slots[0]).unwrap().size.height < 36.0);
        assert_eq!(ui.rect(slots[1]).unwrap().origin.y, 24.0);
        assert!(ui.document().preorder().len() < 30);
    }

    #[test]
    fn nested_lists_bind_outer_and_inner_scopes_and_recycle_cleanly() {
        let mut source = String::from(
            r##"
            [data]

            [ui]
            width = 200
            height = 200

            [[ui.children]]
            name = "groups"
            direction = "column"
            width = 200
            height = 200
            overflow = "scroll"
            for_each = "groups"
            item_extent = 100

            [[ui.children.children]]
            direction = "column"
            background = "#222222"

            [[ui.children.children.children]]
            height = 20
            text = "{item.name} #{index}"

            [[ui.children.children.children]]
            width = "100%"
            height = 60
            direction = "column"
            overflow = "scroll"
            for_each = "item.children"
            item_extent = 20

            [[ui.children.children.children.children]]
            background = "#333333"

            [[ui.children.children.children.children.children]]
            text = "{item.name} #{index}"
            "##,
        );
        for group in 0..30 {
            let children: Vec<String> = (0..10)
                .map(|child| format!("{{ name = \"G{group}-C{child}\" }}"))
                .collect();
            source.push_str(&format!(
                "\n[[data.groups]]\nname = \"Group {group}\"\nchildren = [{}]\n",
                children.join(", ")
            ));
        }
        let mut ui = Ui::from_toml(&source, Size::new(200.0, 200.0));
        let list = ui.document().find("groups").unwrap();
        let content = ui.document().list_content(list).unwrap();
        let text_of = |ui: &Ui, root: NodeId| {
            ui.document()
                .subtree(root)
                .into_iter()
                .filter_map(|id| ui.resolved(id).and_then(|resolved| resolved.text.clone()))
                .collect::<Vec<_>>()
                .join("|")
        };
        let outer_slots = ui.document().node(content).children().to_vec();
        assert_eq!(outer_slots.len(), 2);
        assert_eq!(
            text_of(&ui, outer_slots[0]),
            "Group 0 #0|G0-C0 #0|G0-C1 #1|G0-C2 #2"
        );
        assert_eq!(
            text_of(&ui, outer_slots[1]),
            "Group 1 #1|G1-C0 #0|G1-C1 #1|G1-C2 #2"
        );
        let nested = ui.document().node(outer_slots[0]).children()[1];
        assert!(ui.document().node(nested).list_source().is_some());
        let nested_content = ui.document().list_content(nested).unwrap();
        assert_eq!(ui.document().node(nested_content).children().len(), 3);
        assert!(ui.scroll_to(nested, Point::new(0.0, 100.0)));
        assert_eq!(
            text_of(&ui, outer_slots[0]),
            "Group 0 #0|G0-C5 #5|G0-C6 #6|G0-C7 #7"
        );
        let original_roots: HashSet<NodeId> = outer_slots.iter().copied().collect();
        assert!(ui.scroll_to(list, Point::new(0.0, 2000.0)));
        ui.update();
        let outer_slots = ui.document().node(content).children().to_vec();
        assert_eq!(outer_slots.len(), 2);
        assert_eq!(
            outer_slots.iter().copied().collect::<HashSet<_>>(),
            original_roots
        );
        assert_eq!(
            text_of(&ui, outer_slots[0]),
            "Group 20 #20|G20-C0 #0|G20-C1 #1|G20-C2 #2"
        );
        assert_eq!(
            text_of(&ui, outer_slots[1]),
            "Group 21 #21|G21-C0 #0|G21-C1 #1|G21-C2 #2"
        );
        assert!(ui.document().preorder().len() < 40);
        ui.store_mut().set(
            &Path::parse("groups.20.children.1.name"),
            Value::Text("Edited".into()),
        );
        ui.update();
        assert!(text_of(&ui, outer_slots[0]).contains("Edited #1"));
        assert!(!ui.scene().is_empty());
    }

    #[test]
    fn grid_list_virtualizes_rows_across_columns() {
        let items: Vec<String> = (0..1000)
            .map(|index| format!("{{ title = \"Item {index}\" }}"))
            .collect();
        let source = format!(
            r##"
            [data]
            items = [{}]

            [ui]
            width = 300
            height = 200

            [[ui.children]]
            name = "grid"
            direction = "column"
            width = 300
            height = 200
            overflow = "scroll"
            for_each = "items"
            item_extent = 50
            columns = 3

            [[ui.children.children]]
            background = "#222222"

            [[ui.children.children.children]]
            text = "{{item.title}} #{{index}}"
            "##,
            items.join(", ")
        );
        let mut ui = Ui::from_toml(&source, Size::new(300.0, 200.0));
        let grid = ui.document().find("grid").unwrap();
        let content = ui.document().list_content(grid).unwrap();
        assert_eq!(
            ui.document().node(content).style().display,
            spes_document::Display::Grid
        );
        assert_eq!(
            ui.document().node(content).style().height,
            spes_document::Dimension::Length(16700.0)
        );
        let slots = ui.document().node(content).children().to_vec();
        assert_eq!(slots.len(), 12);
        let text_of = |ui: &Ui, root: NodeId| {
            ui.document()
                .subtree(root)
                .into_iter()
                .find_map(|id| ui.resolved(id).and_then(|resolved| resolved.text.clone()))
                .unwrap()
        };
        assert_eq!(text_of(&ui, slots[0]), "Item 0 #0");
        assert_eq!(text_of(&ui, slots[11]), "Item 11 #11");
        let first = *ui.rect(slots[0]).unwrap();
        let second = *ui.rect(slots[1]).unwrap();
        let third = *ui.rect(slots[2]).unwrap();
        let fourth = *ui.rect(slots[3]).unwrap();
        assert!(
            (first.size.width - 100.0).abs() < 0.5,
            "cell width {}",
            first.size.width
        );
        assert!(
            (first.size.height - 50.0).abs() < 0.5,
            "cell height {}",
            first.size.height
        );
        assert!((second.origin.x - 100.0).abs() < 0.5);
        assert!((third.origin.x - 200.0).abs() < 0.5);
        assert!((fourth.origin.y - 50.0).abs() < 0.5);
        let original: HashSet<NodeId> = slots.iter().copied().collect();
        assert!(ui.scroll_to(grid, Point::new(0.0, 5000.0)));
        let slots = ui.document().node(content).children().to_vec();
        assert_eq!(slots.len(), 12);
        assert_eq!(slots.iter().copied().collect::<HashSet<_>>(), original);
        assert_eq!(text_of(&ui, slots[0]), "Item 300 #300");
        assert_eq!(text_of(&ui, slots[11]), "Item 311 #311");
        ui.store_mut().set(
            &Path::parse("items.301.title"),
            Value::Text("Edited".into()),
        );
        ui.update();
        assert_eq!(
            text_of(&ui, ui.document().node(content).children()[1]),
            "Edited #301"
        );
        assert!(!ui.scene().is_empty());
    }

    #[test]
    fn rich_text_spans_resolve_style_and_reflow_on_updates() {
        let source = r##"
            [data]
            name = "Ada"

            [ui]
            width = 160
            height = 80

            [[ui.children]]
            name = "rich"
            spans = [
                { text = "Hello ", color = "#ff0000", font_size = 18 },
                { text = "{name}", color = "#00ff00", font_style = "italic", font_weight = 700, font_stretch = "condensed", font_features = { liga = false }, font_variations = { wght = 650, opsz = 48, GRAD = 20 }, font_size = 22 },
            ]
            "##;
        let mut ui = Ui::from_toml(source, Size::new(160.0, 80.0));
        let rich = ui.document().find("rich").unwrap();
        let resolved = ui.resolved(rich).unwrap();
        assert_eq!(resolved.text.as_deref(), Some("Hello Ada"));
        assert_eq!(resolved.spans.len(), 2);
        assert_eq!(resolved.spans[1].text, "Ada");
        assert_eq!(resolved.spans[1].style.weight, Some(700));
        assert_eq!(
            resolved.spans[1].style.style,
            Some(spes_document::FontStyle::Italic)
        );
        assert_eq!(
            resolved.spans[1].style.stretch,
            Some(spes_document::FontStretch::Condensed)
        );
        assert_eq!(
            resolved.spans[1].style.features.as_deref(),
            Some(
                [spes_document::FontFeature {
                    tag: *b"liga",
                    value: 0
                }]
                .as_slice()
            )
        );
        assert_eq!(
            resolved.spans[1].style.variations.as_deref(),
            Some(
                [
                    spes_document::FontVariation {
                        tag: *b"GRAD",
                        value: 20.0
                    },
                    spes_document::FontVariation {
                        tag: *b"opsz",
                        value: 48.0
                    },
                    spes_document::FontVariation {
                        tag: *b"wght",
                        value: 650.0
                    },
                ]
                .as_slice()
            )
        );
        let rect = *ui.rect(rich).unwrap();
        assert!(rect.size.width > 0.0 && rect.size.height > 0.0);
        ui.store_mut()
            .set(&Path::parse("name"), Value::Text("Grace".into()));
        ui.update();
        let updated = ui.resolved(rich).unwrap();
        assert_eq!(updated.text.as_deref(), Some("Hello Grace"));
        assert_eq!(updated.spans[1].text, "Grace");
        assert_ne!(ui.rect(rich).unwrap().size.width, rect.size.width);
        assert!(!ui.scene().is_empty());
    }

    #[test]
    fn components_expand_with_scoped_props_slots_and_theme_tokens() {
        let source = r##"
            [theme]
            surface = "#112233"
            accent = "#ff0000"

            [data]
            user = { name = "Ada", role = "Admin" }
            count = 2

            [components.card]
            direction = "column"
            padding = 4
            background = "$surface"

            [[components.card.children]]
            text = "{title}"
            color = "$accent"

            [[components.card.children]]
            slot = "header"

            [[components.card.children]]
            slot = "default"

            [ui]
            width = 200
            height = 120

            [[ui.children]]
            component = "card"
            name = "card1"

            [ui.children.props]
            title = "{user.name}"

            [[ui.children.children]]
            slot = "header"
            name = "heading"
            text = "{user.role}"

            [[ui.children.children]]
            name = "body"
            text = "Count {count}"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 120.0));
        let card = ui.document().find("card1").unwrap();
        let heading = ui.document().find("card1.heading").unwrap();
        let body = ui.document().find("card1.body").unwrap();
        assert_eq!(ui.resolved(heading).unwrap().text.as_deref(), Some("Admin"));
        assert_eq!(ui.resolved(body).unwrap().text.as_deref(), Some("Count 2"));
        let subtree = ui.document().subtree(card);
        let title = subtree
            .iter()
            .copied()
            .find(|id| {
                ui.resolved(*id)
                    .is_some_and(|node| node.text.as_deref() == Some("Ada"))
            })
            .expect("the component prop renders the bound user name");
        let background = |ui: &Ui, id| {
            ui.resolved(id)
                .unwrap()
                .style
                .background
                .solid_color()
                .expect("expected a solid background")
                .to_rgba8()
        };
        assert_eq!(background(&ui, card), [0x11, 0x22, 0x33, 0xff]);
        assert_eq!(
            ui.resolved(title).unwrap().style.text.color.to_rgba8(),
            [0xff, 0, 0, 0xff]
        );
        let generation = ui.generation();
        ui.store_mut()
            .set(&Path::parse("theme.surface"), Value::Text("#445566".into()));
        ui.update();
        assert!(ui.generation() > generation);
        assert_eq!(background(&ui, card), [0x44, 0x55, 0x66, 0xff]);
        let generation = ui.generation();
        ui.store_mut()
            .set(&Path::parse("user.name"), Value::Text("Grace".into()));
        ui.update();
        assert!(ui.generation() > generation);
        assert!(ui.document().subtree(card).iter().any(|id| {
            ui.resolved(*id)
                .is_some_and(|node| node.text.as_deref() == Some("Grace"))
        }));
    }

    #[test]
    fn components_inside_virtualized_lists_rebind_through_props() {
        let mut source = String::from(
            r##"
            [components.row]
            direction = "row"
            width = "100%"
            height = 40
            pointer = true

            [[components.row.children]]
            width = 100
            height = 40
            text = "{label}"

            [ui]
            width = 200
            height = 80

            [[ui.children]]
            name = "list"
            direction = "column"
            width = 200
            height = 80
            overflow = "scroll"
            for_each = "items"
            item_extent = 40

            [[ui.children.children]]
            component = "row"
            props = { label = "Item {index}" }
            "##,
        );
        for index in 0..12 {
            source.push_str(&format!("\n[[data.items]]\nvalue = {index}\n"));
        }
        let mut ui = Ui::from_toml(&source, Size::new(200.0, 80.0));
        let list = ui.document().find("list").unwrap();
        let content = ui.document().list_content(list).unwrap();
        let texts = |ui: &Ui| -> Vec<String> {
            ui.document()
                .node(content)
                .children()
                .iter()
                .map(|root| {
                    ui.document()
                        .subtree(*root)
                        .into_iter()
                        .filter_map(|id| ui.resolved(id).and_then(|node| node.text.clone()))
                        .collect::<Vec<_>>()
                        .join("|")
                })
                .collect()
        };
        assert_eq!(texts(&ui), vec!["Item 0", "Item 1"]);
        assert!(ui.scroll_to(list, Point::new(0.0, 200.0)));
        let slots = ui.document().node(content).children().to_vec();
        assert_eq!(slots.len(), 2);
        assert_eq!(texts(&ui), vec!["Item 5", "Item 6"]);
        assert!(!ui.scene().is_empty());
    }

    #[test]
    fn components_with_lists_resolve_prop_sources_and_item_scopes() {
        let source = r##"
            [data]
            rows = [{ value = "Alpha" }, { value = "Beta" }, { value = "Gamma" }]

            [components.listbox]
            direction = "column"
            width = 120
            height = 40
            overflow = "scroll"
            for_each = "source_items"
            item_extent = 20

            [[components.listbox.children]]
            width = 120
            height = 20
            text = "{item.value}"

            [ui]
            width = 140
            height = 80

            [[ui.children]]
            component = "listbox"
            name = "box"
            props = { source_items = "{rows}" }
            "##;
        let mut ui = Ui::from_toml(source, Size::new(140.0, 80.0));
        let list = ui.document().find("box").unwrap();
        let content = ui.document().list_content(list).unwrap();
        let texts = |ui: &Ui| -> Vec<String> {
            ui.document()
                .node(content)
                .children()
                .iter()
                .map(|root| {
                    ui.document()
                        .subtree(*root)
                        .into_iter()
                        .filter_map(|id| ui.resolved(id).and_then(|node| node.text.clone()))
                        .collect::<Vec<_>>()
                        .join("|")
                })
                .collect()
        };
        assert_eq!(texts(&ui), vec!["Alpha", "Beta"]);
        assert!(ui.scroll_to(list, Point::new(0.0, 20.0)));
        assert_eq!(texts(&ui), vec!["Beta", "Gamma"]);
        ui.store_mut()
            .set(&Path::parse("rows.0.value"), Value::Text("Changed".into()));
        ui.update();
        assert!(ui.scroll_to(list, Point::new(0.0, 0.0)));
        assert_eq!(texts(&ui), vec!["Changed", "Beta"]);
    }

    #[test]
    fn dynamic_style_bindings_update_layout_and_theme() {
        let source = r##"
            [data]
            panel_width = 40

            [theme]
            surface = "#102030"

            [ui]
            width = 120
            height = 80
            background = "$surface"

            [[ui.children]]
            name = "panel"
            width = "{panel_width}"
            height = 20
            "##;
        let mut ui = Ui::from_toml(source, Size::new(120.0, 80.0));
        let root = ui.document().root();
        let panel = ui.document().find("panel").unwrap();
        assert_eq!(ui.rect(panel).unwrap().size.width, 40.0);
        let background = |ui: &Ui| {
            ui.resolved(root)
                .unwrap()
                .style
                .background
                .solid_color()
                .expect("expected a solid background")
                .to_rgba8()
        };
        assert_eq!(background(&ui), [0x10, 0x20, 0x30, 0xff]);
        ui.store_mut()
            .set(&Path::parse("panel_width"), Value::Int(70));
        ui.update();
        assert_eq!(ui.rect(panel).unwrap().size.width, 70.0);
        ui.store_mut()
            .set(&Path::parse("theme.surface"), Value::Text("#abcdef".into()));
        ui.update();
        assert_eq!(background(&ui), [0xab, 0xcd, 0xef, 0xff]);
    }

    #[test]
    fn state_machine_emissions_drive_visibility_bindings() {
        let source = r##"
            [machines.checkout]
            initial = "idle"

            [machines.checkout.transitions]
            idle = { submit = "loading" }
            loading = { resolve = "done", reject = "error" }
            done = { reset = "idle" }
            error = { reset = "idle" }

            [actions.submit]
            emit = { machine = "checkout", event = "submit" }

            [actions.resolve]
            emit = { machine = "checkout", event = "resolve" }

            [actions.reset]
            emit = { machine = "checkout", event = "reset" }

            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "idle_view"
            visible = "{machines.checkout.idle}"
            width = 40
            height = 20
            background = "#00ff00"

            [[ui.children]]
            name = "loading_view"
            visible = "{machines.checkout.loading}"
            width = 40
            height = 20
            background = "#ff0000"

            [[ui.children]]
            name = "done_view"
            visible = "{machines.checkout.done}"
            width = 40
            height = 20
            background = "#0000ff"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let idle = ui.document().find("idle_view").unwrap();
        let loading = ui.document().find("loading_view").unwrap();
        let done = ui.document().find("done_view").unwrap();
        assert_eq!(ui.machine_state("checkout"), "idle");
        assert!(ui.resolved(idle).unwrap().visible);
        assert!(!ui.resolved(loading).unwrap().visible);
        assert!(ui.invoke_action("submit", None));
        assert_eq!(ui.machine_state("checkout"), "loading");
        assert!(!ui.resolved(idle).unwrap().visible);
        assert!(ui.resolved(loading).unwrap().visible);
        assert_eq!(ui.rect(loading).unwrap().size.width, 40.0);
        assert!(ui.invoke_action("resolve", None));
        assert_eq!(ui.machine_state("checkout"), "done");
        assert!(!ui.resolved(loading).unwrap().visible);
        assert!(ui.resolved(done).unwrap().visible);
        assert!(ui.invoke_action("reset", None));
        assert_eq!(ui.machine_state("checkout"), "idle");
    }

    #[test]
    fn rich_text_data_binds_resolves_and_external_updates_merge_ranges() {
        use std::collections::BTreeMap;
        let source = r##"
            [data.note]
            text = "Hello world"
            spans = [
                { start = 0, end = 5, color = "#ff0000", font_weight = 700 },
            ]

            [ui]
            width = 240
            height = 100

            [[ui.children]]
            name = "label"
            text = "{note}"

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{note}"
            width = 180
            height = 30
            position = "absolute"
            left = 10
            top = 40
            pointer = true
            focusable = true
            "##;
        let mut ui = Ui::from_toml(source, Size::new(240.0, 100.0));
        let label = ui.document().find("label").unwrap();
        let field = ui.document().find("field").unwrap();
        let stored = ui.store().expect(&Path::parse("note")).as_rich_text();
        assert_eq!(stored.text(), "Hello world");
        assert_eq!(stored.spans().len(), 1);
        assert_eq!(stored.spans()[0].start, 0);
        assert_eq!(stored.spans()[0].end, 5);
        let red = spes_color::Color::from_hex("#ff0000");
        let resolved = ui.resolved(label).unwrap();
        assert_eq!(resolved.text.as_deref(), Some("Hello world"));
        assert_eq!(resolved.spans.len(), 2);
        assert_eq!(resolved.spans[0].text, "Hello");
        assert_eq!(resolved.spans[0].style.color, Some(red));
        assert_eq!(resolved.spans[0].style.weight, Some(700));
        assert_eq!(resolved.spans[1].text, " world");
        assert_eq!(resolved.spans[1].style.color, None);
        ui.set_focus(Some(field));
        let spans = ui.selected_spans().unwrap();
        assert_eq!(spans[0].1.color, Some(red));
        assert_eq!(spans[0].1.weight, 700);
        ui.store_mut().set(
            &Path::parse("note"),
            Value::Text("Hello brave world".into()),
        );
        ui.update();
        let merged = ui.store().expect(&Path::parse("note"));
        let rich = merged.as_rich_text();
        assert_eq!(rich.text(), "Hello brave world");
        assert_eq!(rich.spans().len(), 1);
        assert_eq!((rich.spans()[0].start, rich.spans()[0].end), (0, 5));
        assert_eq!(
            rich.spans()[0].style.get("font_weight"),
            Some(&Value::Int(700))
        );
        let updates = RichText::new(
            "Hello brave world",
            vec![RichTextSpan::new(
                6,
                11,
                BTreeMap::from([
                    ("color".to_string(), Value::Text("#0000ff".into())),
                    ("font_style".to_string(), Value::Text("italic".into())),
                ]),
            )],
        );
        ui.store_mut()
            .set(&Path::parse("note"), Value::RichText(updates));
        ui.update();
        let merged = ui.store().expect(&Path::parse("note"));
        let rich = merged.as_rich_text();
        assert_eq!(rich.spans().len(), 2);
        assert_eq!((rich.spans()[0].start, rich.spans()[0].end), (0, 5));
        assert_eq!((rich.spans()[1].start, rich.spans()[1].end), (6, 11));
        assert_eq!(
            rich.spans()[1].style.get("color"),
            Some(&Value::Text("#0000ff".into()))
        );
        let resolved = ui.resolved(label).unwrap();
        assert!(resolved.spans.iter().any(|span| span.text == "brave"
            && span.style.style == Some(spes_document::FontStyle::Italic)));
    }

    #[test]
    fn text_input_undo_redo_persists_text_and_styles() {
        let source = r##"
            [data]
            note = "abc"

            [ui]
            width = 240
            height = 100

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{note}"
            width = 180
            height = 30
            pointer = true
            focusable = true
            "##;
        let mut ui = Ui::from_toml(source, Size::new(240.0, 100.0));
        let field = ui.document().find("field").unwrap();
        ui.set_focus(Some(field));
        let end = KeyInput::new(Key::Named(NamedKey::End), KeyState::Pressed);
        ui.key(end);
        let typed = KeyInput::new(Key::Character("d".into()), KeyState::Pressed);
        ui.key(typed);
        assert_eq!(ui.store().expect(&Path::parse("note")).as_text(), "abcd");
        assert!(ui.undo());
        assert_eq!(ui.store().expect(&Path::parse("note")).as_text(), "abc");
        assert!(ui.redo());
        assert_eq!(ui.store().expect(&Path::parse("note")).as_text(), "abcd");
        assert!(ui.select_all());
        let accent = spes_color::Color::from_hex("#ff0000");
        assert!(ui.style_selection(spes_document::TextStylePatch {
            color: Some(accent),
            weight: Some(700),
            ..spes_document::TextStylePatch::default()
        }));
        let stored = ui.store().expect(&Path::parse("note"));
        assert_eq!(stored.as_rich_text().spans().len(), 1);
        assert!(
            ui.resolved(field)
                .unwrap()
                .spans
                .iter()
                .all(|span| span.style.color == Some(accent) && span.style.weight == Some(700))
        );
        assert!(ui.undo());
        let undone = ui.store().expect(&Path::parse("note"));
        assert_eq!(undone.as_text(), "abcd");
        assert!(undone.as_rich_text().spans().is_empty());
        assert!(ui.redo());
        let redone = ui.store().expect(&Path::parse("note"));
        assert_eq!(redone.as_rich_text().spans().len(), 1);
        let ctrl_z = KeyInput::new(Key::Character("z".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        ui.key(ctrl_z);
        assert!(
            ui.store()
                .expect(&Path::parse("note"))
                .as_rich_text()
                .spans()
                .is_empty()
        );
        let ctrl_y = KeyInput::new(Key::Character("y".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        ui.key(ctrl_y);
        assert_eq!(
            ui.store()
                .expect(&Path::parse("note"))
                .as_rich_text()
                .spans()
                .len(),
            1
        );
        assert!(!ui.scene().is_empty());
    }

    #[test]
    fn validation_states_events_and_component_two_way_binding() {
        let source = r##"
            [data]
            name = "ab"

            [components.field]
            role = "text_input"
            text = "{value}"
            width = 120
            height = 24
            pointer = true
            focusable = true
            validate = { required = true, min_length = 3, max_length = 8, pattern = "^[a-z]+$", message = "invalid name" }

            [components.field.states.invalid]
            border_width = 2
            border_color = "#ff0000"

            [ui]
            width = 200
            height = 100

            [[ui.children]]
            component = "field"
            name = "field"
            props = { value = "{name}" }
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 100.0));
        let field = ui.document().find("field").unwrap();
        let root = ui.document().root();
        assert_eq!(ui.resolved(field).unwrap().text.as_deref(), Some("ab"));
        assert_eq!(ui.valid(field), Some(false));
        assert_eq!(ui.validation_error(field), Some("invalid name"));
        assert_eq!(ui.resolved(field).unwrap().style.border_width.top, 2.0);
        assert!(!ui.form_valid(root));
        let semantic = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id == field)
            .unwrap();
        assert!(semantic.invalid);
        assert_eq!(semantic.validation_error.as_deref(), Some("invalid name"));
        ui.set_focus(Some(field));
        let typed = KeyInput::new(Key::Character("c".into()), KeyState::Pressed);
        assert_eq!(ui.key(typed), None);
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "abc");
        assert_eq!(ui.valid(field), Some(true));
        assert!(ui.form_valid(root));
        assert_eq!(ui.resolved(field).unwrap().style.border_width.top, 0.0);
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::ValidationChanged {
                node,
                valid: true,
                message: None,
            } if *node == field
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::TextChanged { node, text } if *node == field && text == "abc"
        )));
        assert!(ui.paste_text("Bad!"));
        assert_eq!(ui.valid(field), Some(false));
        assert!(!ui.form_valid(root));
        assert!(!ui.scene().is_empty());
    }

    const RED_PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8, 6,
        0, 0, 0, 169, 241, 158, 126, 0, 0, 0, 18, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240,
        31, 25, 51, 144, 46, 0, 0, 60, 64, 31, 225, 224, 129, 119, 180, 0, 0, 0, 0, 73, 69, 78, 68,
        174, 66, 96, 130,
    ];

    #[test]
    fn async_image_pipeline_notifies_repaints_and_honors_budget() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        let source = r##"
            [ui]
            width = 80
            height = 80
            background = "#000000"

            [[ui.children]]
            name = "photo"
            width = 80
            height = 80
            background = { image = "photo", fit = "fill" }
            "##;
        let resources = UiResources::shared_with_atlas(
            spes_image::ImageStore::new(),
            spes_image::ImageAtlas::new(16),
        );
        let notified = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&notified);
        resources
            .lock()
            .expect("resources are free")
            .set_image_notifier(move || {
                counter.fetch_add(1, Ordering::Relaxed);
            });
        {
            let mut resources = resources.lock().expect("resources are free");
            resources.load_image("spare", ImageSource::Encoded(RED_PNG.to_vec()));
            resources.load_image("photo", ImageSource::Encoded(RED_PNG.to_vec()));
        }
        let mut ui =
            Ui::from_toml_with_resources(Arc::clone(&resources), source, Size::new(80.0, 80.0));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            ui.update();
            let ready = ui
                .scene()
                .instances()
                .iter()
                .any(|instance| instance.kind == spes_paint::KIND_IMAGE);
            if ready
                && ui
                    .image_state("spare")
                    .is_some_and(|state| matches!(state, spes_image::ImageState::Ready(_)))
            {
                break;
            }
            assert!(Instant::now() < deadline, "async images became visible");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(notified.load(Ordering::Relaxed) > 0);
        let budget = 16 * 16 * 4 + 4 * 4 * 4;
        assert!(
            ui.resources()
                .lock()
                .expect("resources")
                .image_memory_usage()
                > budget
        );
        ui.set_image_budget(budget);
        let resources = ui.resources();
        let resources = resources.lock().expect("resources");
        assert!(resources.image_memory_usage() <= budget);
        assert_eq!(resources.image_store_memory(), 4 * 4 * 4);
    }

    #[test]
    fn touches_emit_gestures_focus_and_tap_clicks() {
        let source = r##"
            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "pad"
            pointer = true
            focusable = true
            width = 100
            height = 100
            background = "#222222"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let pad = ui.document().find("pad").unwrap();
        let first = ui.pointer_event(PointerEvent::touch(
            1,
            PointerPhase::Started,
            Point::new(20.0, 20.0),
            Some(0.5),
            true,
        ));
        assert!(first.iter().any(|event| matches!(
            event,
            UiEvent::Pointer { target: Some(target), .. } if *target == pad
        )));
        assert_eq!(ui.focused(), Some(pad));
        let second = ui.pointer_event(PointerEvent::touch(
            2,
            PointerPhase::Started,
            Point::new(60.0, 20.0),
            Some(0.5),
            false,
        ));
        assert!(second.iter().any(|event| matches!(
            event,
            UiEvent::Gesture(GestureEvent {
                target: Some(target),
                kind: GestureKind::Pinch { .. },
                phase: GesturePhase::Started,
                ..
            }) if *target == pad
        )));
        let moved = ui.pointer_event(PointerEvent::touch(
            2,
            PointerPhase::Moved,
            Point::new(80.0, 20.0),
            Some(0.5),
            false,
        ));
        assert!(moved.iter().any(|event| matches!(
            event,
            UiEvent::Gesture(GestureEvent {
                kind: GestureKind::Pinch { scale },
                phase: GesturePhase::Moved,
                ..
            }) if (*scale - 1.5).abs() < 0.01
        )));
        let ended = ui.pointer_event(PointerEvent::touch(
            1,
            PointerPhase::Ended,
            Point::new(20.0, 20.0),
            None,
            true,
        ));
        assert!(ended.iter().any(|event| matches!(
            event,
            UiEvent::Gesture(GestureEvent {
                phase: GesturePhase::Ended,
                ..
            })
        )));
        assert!(!ended.iter().any(|event| matches!(event, UiEvent::Click(_))));
        let last = ui.pointer_event(PointerEvent::touch(
            2,
            PointerPhase::Ended,
            Point::new(80.0, 20.0),
            None,
            false,
        ));
        assert!(!last.iter().any(|event| matches!(event, UiEvent::Click(_))));
        let tap = ui.pointer_event(PointerEvent::touch(
            3,
            PointerPhase::Started,
            Point::new(30.0, 30.0),
            None,
            true,
        ));
        assert!(
            tap.iter()
                .any(|event| matches!(event, UiEvent::Pointer { .. }))
        );
        let released = ui.pointer_event(PointerEvent::touch(
            3,
            PointerPhase::Ended,
            Point::new(30.0, 30.0),
            None,
            true,
        ));
        assert!(
            released
                .iter()
                .any(|event| matches!(event, UiEvent::Click(target) if *target == pad))
        );
    }

    #[test]
    fn pointer_capture_routes_moves_and_releases_on_up() {
        let source = r##"
            [ui]
            width = 120
            height = 60

            [[ui.children]]
            name = "drag"
            pointer = true
            position = "absolute"
            left = 0
            top = 0
            width = 50
            height = 50
            background = "#ff0000"

            [[ui.children]]
            name = "other"
            pointer = true
            position = "absolute"
            left = 60
            top = 0
            width = 50
            height = 50
            background = "#0000ff"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(120.0, 60.0));
        let drag = ui.document().find("drag").unwrap();
        let other = ui.document().find("other").unwrap();
        let start = Point::new(20.0, 20.0);
        let other_point = Point::new(80.0, 20.0);
        let started = ui.pointer_event(PointerEvent::mouse(PointerPhase::Started, start));
        assert!(started.iter().any(|event| matches!(
            event,
            UiEvent::Pointer { target: Some(target), .. } if *target == drag
        )));
        ui.set_pointer_capture(PointerId::Mouse, drag);
        assert_eq!(ui.pointer_capture(PointerId::Mouse), Some(drag));
        let moved = ui.pointer_event(PointerEvent::mouse(PointerPhase::Moved, other_point));
        assert!(moved.iter().any(|event| matches!(
            event,
            UiEvent::Pointer { target: Some(target), .. } if *target == drag
        )));
        let ended = ui.pointer_event(PointerEvent::mouse(PointerPhase::Ended, other_point));
        assert!(
            ended
                .iter()
                .any(|event| matches!(event, UiEvent::Click(target) if *target == drag))
        );
        assert_eq!(ui.pointer_capture(PointerId::Mouse), None);
        assert_eq!(ui.hit_test(other_point), Some(other));
    }

    #[test]
    fn touch_drag_and_trackpad_phase_scroll_precisely() {
        let source = r##"
            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "scroller"
            width = 100
            height = 100
            overflow = "scroll"

            [[ui.children.children]]
            name = "content"
            width = 100
            height = 400
            background = "#ffffff"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let scroller = ui.document().find("scroller").unwrap();
        let point = Point::new(50.0, 80.0);
        assert!(ui.scroll(
            point,
            ScrollInput {
                delta: Point::new(0.0, 12.5),
                source: ScrollSource::Trackpad,
                phase: ScrollPhase::Started,
            }
        ));
        assert_eq!(ui.scroll_offset(scroller).unwrap().y, 12.5);
        assert!(ui.scroll(
            point,
            ScrollInput {
                delta: Point::new(0.0, 7.5),
                source: ScrollSource::Trackpad,
                phase: ScrollPhase::Moved,
            }
        ));
        assert_eq!(ui.scroll_offset(scroller).unwrap().y, 20.0);
        assert!(ui.scroll(
            point,
            ScrollInput {
                delta: Point::ZERO,
                source: ScrollSource::Trackpad,
                phase: ScrollPhase::Ended,
            }
        ));
        let before = ui.scroll_offset(scroller).unwrap().y;
        assert!(ui.is_animating());
        ui.advance(0.016);
        assert!(ui.scroll_offset(scroller).unwrap().y > before);

        ui.scroll_to(scroller, Point::ZERO);
        let started = ui.pointer_event(PointerEvent::touch(
            7,
            PointerPhase::Started,
            Point::new(50.0, 60.0),
            None,
            true,
        ));
        assert!(
            !started
                .iter()
                .any(|event| matches!(event, UiEvent::Click(_)))
        );
        let moved = ui.pointer_event(PointerEvent::touch(
            7,
            PointerPhase::Moved,
            Point::new(50.0, 20.0),
            None,
            true,
        ));
        assert!(moved.iter().any(|event| matches!(
            event,
            UiEvent::Pointer { target: Some(target), .. } if *target == scroller
        )));
        assert_eq!(ui.scroll_offset(scroller).unwrap().y, 40.0);
        let ended = ui.pointer_event(PointerEvent::touch(
            7,
            PointerPhase::Ended,
            Point::new(50.0, 20.0),
            None,
            true,
        ));
        assert!(!ended.iter().any(|event| matches!(event, UiEvent::Click(_))));
        assert!(ui.is_animating());
    }

    #[test]
    fn native_gestures_target_hovered_nodes() {
        let source = r##"
            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "canvas"
            pointer = true
            width = 100
            height = 100
            background = "#000000"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let canvas = ui.document().find("canvas").unwrap();
        let produced = ui.gesture(GestureInput {
            kind: GestureKind::Pinch { scale: 1.25 },
            phase: GesturePhase::Moved,
            position: Some(Point::new(20.0, 20.0)),
        });
        assert_eq!(
            produced,
            Some(UiEvent::Gesture(GestureEvent {
                target: Some(canvas),
                kind: GestureKind::Pinch { scale: 1.25 },
                phase: GesturePhase::Moved,
                position: Point::new(20.0, 20.0),
            }))
        );
    }

    #[test]
    fn shared_resources_share_atlases_and_publish_image_changes() {
        let resources = UiResources::shared();
        let source = r##"
            [ui]
            width = 160
            height = 80
            background = "#000000"

            [[ui.children]]
            text = "Shared atlas"
            color = "#ffffff"
            font_size = 24
            "##;
        let mut first =
            Ui::from_toml_with_resources(Arc::clone(&resources), source, Size::new(160.0, 80.0));
        let mut second =
            Ui::from_toml_with_resources(Arc::clone(&resources), source, Size::new(120.0, 60.0));
        assert!(Arc::ptr_eq(&first.resources(), &resources));
        assert!(Arc::ptr_eq(&second.resources(), &resources));
        assert!(
            first
                .scene()
                .instances()
                .iter()
                .any(|instance| instance.kind == spes_paint::KIND_GLYPH)
        );
        assert!(
            second
                .scene()
                .instances()
                .iter()
                .any(|instance| instance.kind == spes_paint::KIND_GLYPH)
        );
        {
            let shared = resources.lock().unwrap();
            assert!(shared.atlas().page_pixels(0).iter().any(|byte| *byte != 0));
        }
        let generation = second.generation();
        let image = spes_image::ImageData::new(4, 4, vec![255; 4 * 4 * 4]);
        first.define_image("swatch", ImageSource::Raster(image));
        second.update();
        assert!(second.generation() > generation);
        let shared = resources.lock().unwrap();
        assert!(shared.images().contains("swatch"));
        assert!(shared.image_revision() > 1);
    }

    #[test]
    fn style_variants_follow_viewport_and_container_queries() {
        let source = r##"
            [queries.compact]
            container = "card"
            max_width = 150

            [queries.narrow]
            max_width = 180

            [ui]
            name = "root"
            width = "100%"
            height = "100%"
            background = "#000000"

            [[ui.children]]
            name = "card"
            width = "100%"
            height = "100%"
            padding = 10
            background = "#111111"

            [[ui.children.children]]
            name = "child"
            width = 50
            height = 20
            background = "#ff0000"
            pointer = true

            [ui.children.children.variants.compact]
            width = 10
            background = "#00ff00"

            [[ui.children]]
            name = "hint"
            position = "absolute"
            left = 0
            top = 0
            width = 20
            height = 20
            background = "#ff0000"
            pointer = true

            [ui.children.variants.narrow]
            background = "#00ff00"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 100.0));
        let child = ui.document().find("child").unwrap();
        let hint = ui.document().find("hint").unwrap();
        assert_eq!(ui.rect(child).unwrap().size.width, 50.0);
        assert_eq!(
            ui.resolved(child).unwrap().style.background,
            spes_document::Background::solid(spes_color::Color::from_hex("#ff0000"))
        );
        assert_eq!(
            ui.resolved(hint).unwrap().style.background,
            spes_document::Background::solid(spes_color::Color::from_hex("#ff0000"))
        );
        ui.set_viewport(Size::new(171.0, 100.0));
        ui.update();
        assert_eq!(ui.rect(child).unwrap().size.width, 50.0);
        ui.set_viewport(Size::new(170.0, 100.0));
        ui.update();
        assert_eq!(ui.rect(child).unwrap().size.width, 10.0);
        assert_eq!(
            ui.resolved(child).unwrap().style.background,
            spes_document::Background::solid(spes_color::Color::from_hex("#00ff00"))
        );
        assert_eq!(
            ui.resolved(hint).unwrap().style.background,
            spes_document::Background::solid(spes_color::Color::from_hex("#00ff00"))
        );
        ui.set_viewport(Size::new(200.0, 100.0));
        ui.update();
        assert_eq!(ui.rect(child).unwrap().size.width, 50.0);
        assert_eq!(
            ui.resolved(hint).unwrap().style.background,
            spes_document::Background::solid(spes_color::Color::from_hex("#ff0000"))
        );
    }

    #[test]
    fn scroll_and_view_timelines_drive_animations_without_continuous_frames() {
        let source = r##"
            [animations.scrub]
            timeline = { kind = "scroll", container = "scroller", axis = "vertical" }
            easing = "linear"
            keyframes = [
                { at = 0.0, opacity = 0.0 },
                { at = 1.0, opacity = 1.0 },
            ]

            [animations.reveal]
            timeline = "view"
            easing = "linear"
            keyframes = [
                { at = 0.0, translate_x = 0.0 },
                { at = 1.0, translate_x = 100.0 },
            ]

            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "scroller"
            position = "absolute"
            left = 0
            top = 0
            width = 100
            height = 100
            direction = "column"
            overflow = "scroll"

            [[ui.children.children]]
            name = "spacer"
            width = 100
            height = 100
            flex_shrink = 0

            [[ui.children.children]]
            name = "target"
            width = 100
            height = 50
            flex_shrink = 0
            animation = "reveal"
            background = "#222222"

            [[ui.children.children]]
            name = "tail"
            width = 100
            height = 150
            flex_shrink = 0

            [[ui.children]]
            name = "indicator"
            position = "absolute"
            left = 0
            top = 0
            width = 10
            height = 10
            animation = "scrub"
            background = "#ffffff"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let scroller = ui.document().find("scroller").unwrap();
        let target = ui.document().find("target").unwrap();
        let indicator = ui.document().find("indicator").unwrap();
        assert_eq!(ui.scroll_limit(scroller).unwrap().height, 200.0);
        assert_eq!(ui.resolved(indicator).unwrap().style.opacity, 0.0);
        assert_eq!(ui.resolved(target).unwrap().style.translate_x, 0.0);
        assert!(!ui.is_animating());
        let generation = ui.generation();
        assert!(ui.scroll_to(scroller, Point::new(0.0, 50.0)));
        assert!(ui.generation() > generation);
        let opacity = ui.resolved(indicator).unwrap().style.opacity;
        assert!((opacity - 0.25).abs() < 1e-4);
        let translate = ui.resolved(target).unwrap().style.translate_x;
        assert!((translate - 100.0 / 3.0).abs() < 1e-2);
        assert!(ui.scroll_to(scroller, Point::new(0.0, 200.0)));
        assert_eq!(ui.resolved(indicator).unwrap().style.opacity, 1.0);
        assert_eq!(ui.resolved(target).unwrap().style.translate_x, 100.0);
        assert!(!ui.is_animating());
        ui.set_reduce_motion(true);
        assert_eq!(ui.resolved(indicator).unwrap().style.opacity, 1.0);
        assert!(ui.scroll_to(scroller, Point::new(0.0, 0.0)));
        assert_eq!(ui.resolved(indicator).unwrap().style.opacity, 1.0);
        ui.set_reduce_motion(false);
        assert_eq!(ui.resolved(indicator).unwrap().style.opacity, 0.0);
        assert_eq!(ui.resolved(target).unwrap().style.translate_x, 0.0);
    }

    #[test]
    fn text_input_double_click_word_deletion_and_single_line_rules() {
        let source = r##"
            [data]
            name = "Hello brave world"
            note = "a"

            [ui]
            width = 360
            height = 120

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{name}"
            width = 300
            height = 30
            position = "absolute"
            left = 10
            top = 10
            color = "#ffffff"
            font_size = 18
            background = "#000000"
            pointer = true
            focusable = true

            [[ui.children]]
            name = "note"
            role = "multiline_text_input"
            text = "{note}"
            width = 300
            height = 60
            position = "absolute"
            left = 10
            top = 50
            color = "#ffffff"
            font_size = 18
            background = "#000000"
            pointer = true
            focusable = true
            "##;
        let mut ui = Ui::from_toml(source, Size::new(360.0, 120.0));
        let field = ui.document().find("field").unwrap();
        let note = ui.document().find("note").unwrap();
        let point = Point::new(15.0, 20.0);
        assert_eq!(ui.pointer_down(point), Some(field));
        ui.pointer_up(point);
        assert_eq!(ui.pointer_down(point), Some(field));
        ui.pointer_up(point);
        assert_eq!(ui.copy_selection().as_deref(), Some("Hello"));
        assert_eq!(ui.pointer_down(point), Some(field));
        ui.pointer_up(point);
        assert_eq!(ui.copy_selection().as_deref(), Some("Hello brave world"));
        ui.set_focus(Some(field));
        let select_all = KeyInput::new(Key::Character("a".into()), KeyState::Pressed)
            .with_modifiers(Modifiers {
                super_key: true,
                ..Modifiers::default()
            });
        assert_eq!(ui.key(select_all), None);
        assert_eq!(ui.copy_selection().as_deref(), Some("Hello brave world"));
        ui.set_focus(Some(field));
        assert!(ui.select_all());
        let backspace = KeyInput::new(Key::Named(NamedKey::Backspace), KeyState::Pressed);
        ui.key(backspace);
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "");
        assert!(ui.paste_text("Hello world"));
        assert_eq!(
            ui.store().expect(&Path::parse("name")).as_text(),
            "Hello world"
        );
        let word_backspace = KeyInput::new(Key::Named(NamedKey::Backspace), KeyState::Pressed)
            .with_modifiers(Modifiers {
                super_key: true,
                ..Modifiers::default()
            });
        ui.key(word_backspace);
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Hello ");
        ui.key(KeyInput::new(
            Key::Named(NamedKey::Enter),
            KeyState::Pressed,
        ));
        ui.key(KeyInput::new(
            Key::Named(NamedKey::Enter),
            KeyState::Released,
        ));
        assert_eq!(ui.store().expect(&Path::parse("name")).as_text(), "Hello ");
        assert!(ui.paste_text("A\r\nB"));
        assert_eq!(
            ui.store().expect(&Path::parse("name")).as_text(),
            "Hello A B"
        );
        ui.ime(ImeEvent::Commit("C\r\nD".into()));
        assert_eq!(
            ui.store().expect(&Path::parse("name")).as_text(),
            "Hello A BC D"
        );
        ui.set_focus(Some(note));
        assert!(ui.paste_text("A\nB"));
        assert_eq!(ui.store().expect(&Path::parse("note")).as_text(), "aA\nB");
        ui.key(KeyInput::new(
            Key::Named(NamedKey::Enter),
            KeyState::Pressed,
        ));
        assert_eq!(ui.store().expect(&Path::parse("note")).as_text(), "aA\nB\n");
    }

    #[test]
    fn keyframe_timeline_group_pause_and_declarative_start() {
        let source = r##"
            [animations.slide]
            duration_ms = 200
            easing = "linear"
            keyframes = [
                { at = 0.0, opacity = 0.0 },
                { at = 1.0, opacity = 1.0 },
            ]

            [animations.shift]
            duration_ms = 100
            easing = "linear"
            keyframes = [
                { at = 0.0, translate_x = 0.0 },
                { at = 1.0, translate_x = 20.0 },
            ]

            [animations.fade]
            duration_ms = 100
            easing = "linear"
            keyframes = [
                { at = 0.0, opacity = 0.0 },
                { at = 1.0, opacity = 1.0 },
            ]

            [animations.intro]
            stagger_ms = 50
            children = ["shift", "fade"]

            [ui]
            width = 100
            height = 100
            direction = "column"

            [[ui.children]]
            name = "box"
            width = 40
            height = 20
            animation = "slide"
            opacity = 1
            background = "#000000"

            [[ui.children]]
            name = "target"
            width = 40
            height = 20
            opacity = 1
            background = "#000000"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let box_node = ui.document().find("box").unwrap();
        let target = ui.document().find("target").unwrap();
        assert_eq!(ui.resolved(box_node).unwrap().style.opacity, 0.0);
        assert!(ui.is_animating());
        ui.advance(0.1);
        assert!((ui.resolved(box_node).unwrap().style.opacity - 0.5).abs() < 0.02);
        ui.advance(0.1);
        assert_eq!(ui.resolved(box_node).unwrap().style.opacity, 1.0);
        assert!(!ui.is_animating());
        assert!((ui.motion_time() - 0.2).abs() < 1e-4);
        assert!(ui.play_animation(target, "intro"));
        assert_eq!(ui.resolved(target).unwrap().style.opacity, 0.0);
        assert_eq!(ui.resolved(target).unwrap().style.translate_x, 0.0);
        ui.advance(0.05);
        assert!((ui.resolved(target).unwrap().style.translate_x - 10.0).abs() < 0.05);
        assert_eq!(ui.resolved(target).unwrap().style.opacity, 0.0);
        ui.advance(0.05);
        assert_eq!(ui.resolved(target).unwrap().style.translate_x, 20.0);
        assert!((ui.resolved(target).unwrap().style.opacity - 0.5).abs() < 0.02);
        ui.advance(0.05);
        assert_eq!(ui.resolved(target).unwrap().style.opacity, 1.0);
        assert!(!ui.is_animating());
        assert!(ui.play_animation(target, "slide"));
        ui.advance(0.05);
        assert!((ui.resolved(target).unwrap().style.opacity - 0.25).abs() < 0.02);
        ui.set_paused(true);
        assert!(!ui.is_animating());
        assert!(!ui.advance(0.1));
        assert!((ui.resolved(target).unwrap().style.opacity - 0.25).abs() < 0.02);
        ui.set_paused(false);
        assert!(ui.is_animating());
        ui.advance(0.15);
        assert_eq!(ui.resolved(target).unwrap().style.opacity, 1.0);
        assert!(!ui.is_animating());
    }

    #[test]
    fn animation_lifecycle_events_infinite_reduced_motion_and_playback() {
        let source = r##"
            [data]
            ended = 0
            last = ""

            [actions.finished]
            add = { path = "ended", by = 1 }
            set = { path = "last", value = "{event.name}" }

            [animations.pulse]
            duration_ms = 100
            delay_ms = 10
            easing = "linear"
            iterations = 2
            direction = "alternate"
            fill = "forwards"
            keyframes = [
                { at = 0.0, opacity = 0.0 },
                { at = 1.0, opacity = 1.0 },
            ]

            [animations.loop]
            duration_ms = 100
            easing = "linear"
            iterations = "infinite"
            direction = "alternate"
            keyframes = [
                { at = 0.0, translate_x = 0.0 },
                { at = 1.0, translate_x = 40.0 },
            ]

            [ui]
            width = 200
            height = 120
            direction = "column"

            [[ui.children]]
            name = "box"
            width = 40
            height = 20
            opacity = 1
            animation = "pulse"
            on_animation_end = "finished"
            background = "#000000"

            [[ui.children]]
            name = "loop_box"
            width = 40
            height = 20
            animation = "loop"
            background = "#000000"

            [[ui.children]]
            name = "target"
            width = 40
            height = 20
            opacity = 1
            on_animation_end = "finished"
            background = "#000000"
        "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 120.0));
        let box_node = ui.document().find("box").unwrap();
        let loop_box = ui.document().find("loop_box").unwrap();
        let target = ui.document().find("target").unwrap();
        assert_eq!(ui.resolved(box_node).unwrap().style.opacity, 1.0);
        ui.advance(0.06);
        assert!((ui.resolved(box_node).unwrap().style.opacity - 0.5).abs() < 0.02);
        ui.advance(0.1);
        assert!((ui.resolved(box_node).unwrap().style.opacity - 0.5).abs() < 0.02);
        ui.advance(0.1);
        assert_eq!(ui.resolved(box_node).unwrap().style.opacity, 0.0);
        assert_eq!(ui.store().expect(&Path::parse("ended")).as_int(), 1);
        assert_eq!(ui.store().expect(&Path::parse("last")).as_text(), "pulse");
        assert!(ui.is_animating());
        ui.advance(0.25);
        assert!(ui.is_animating());
        assert!(ui.resolved(loop_box).unwrap().style.translate_x > 0.0);
        assert_eq!(ui.store().expect(&Path::parse("ended")).as_int(), 1);
        ui.set_reduce_motion(true);
        assert!(!ui.is_animating());
        assert_eq!(ui.resolved(loop_box).unwrap().style.translate_x, 40.0);
        ui.set_reduce_motion(false);

        assert!(ui.play_animation(target, "pulse"));
        assert_eq!(ui.resolved(target).unwrap().style.opacity, 1.0);
        ui.advance(0.06);
        assert!((ui.resolved(target).unwrap().style.opacity - 0.5).abs() < 0.02);
        ui.advance(0.2);
        assert_eq!(ui.resolved(target).unwrap().style.opacity, 0.0);
        assert_eq!(ui.store().expect(&Path::parse("ended")).as_int(), 2);
        assert_eq!(ui.store().expect(&Path::parse("last")).as_text(), "pulse");
    }

    #[test]
    fn reduced_motion_snaps_animation_transitions_and_scroll() {
        let source = r##"
            [animations.fade]
            duration_ms = 500
            easing = "linear"
            keyframes = [
                { at = 0.0, opacity = 0.0 },
                { at = 1.0, opacity = 1.0 },
            ]

            [ui]
            width = 120
            height = 100
            direction = "column"

            [[ui.children]]
            name = "banner"
            width = 100
            height = 20
            flex_shrink = 0
            animation = "fade"
            opacity = 1
            background = "#000000"

            [[ui.children]]
            name = "button"
            width = 60
            height = 20
            flex_shrink = 0
            pointer = true
            background = "#000000"
            transition = { duration_ms = 200, easing = "linear" }

            [ui.children.states.hover]
            background = "#ffffff"

            [[ui.children]]
            name = "viewport"
            width = 100
            height = 40
            flex_shrink = 0
            overflow = "scroll"
            pointer = true

            [[ui.children.children]]
            name = "content"
            width = 100
            height = 200
            flex_shrink = 0
            "##;
        let mut ui = Ui::from_toml(source, Size::new(120.0, 100.0));
        let banner = ui.document().find("banner").unwrap();
        let button = ui.document().find("button").unwrap();
        let viewport = ui.document().find("viewport").unwrap();
        assert_eq!(ui.resolved(banner).unwrap().style.opacity, 0.0);
        ui.set_reduce_motion(true);
        assert_eq!(ui.resolved(banner).unwrap().style.opacity, 1.0);
        assert!(!ui.is_animating());
        ui.pointer_move(Point::new(10.0, 30.0));
        assert_eq!(ui.hovered(), Some(button));
        let color = ui
            .resolved(button)
            .unwrap()
            .style
            .background
            .solid_color()
            .expect("expected a solid background");
        assert_eq!(color.to_rgba8()[0], 255);
        assert!(!ui.is_animating());
        let limit = ui.scroll_limit(viewport).unwrap();
        assert!(ui.scroll_at(Point::new(10.0, 50.0), Point::new(0.0, 1000.0)));
        assert_eq!(ui.scroll_offset(viewport).unwrap().y, limit.height);
        assert!(!ui.is_animating());
    }

    #[test]
    fn motion_matches_across_refresh_rates() {
        let source = r##"
            [animations.slide]
            duration_ms = 1000
            easing = "linear"
            keyframes = [
                { at = 0.0, opacity = 0.0 },
                { at = 1.0, opacity = 1.0 },
            ]

            [ui]
            width = 100
            height = 100
            direction = "column"

            [[ui.children]]
            name = "box"
            width = 40
            height = 20
            animation = "slide"
            opacity = 1

            [[ui.children]]
            name = "spring"
            width = 40
            height = 20
            opacity = 1
            transition = { stiffness = 320, damping = 32, mass = 1 }

            [ui.children.states.hover]
            opacity = 0.5
            "##;
        let mut sixty = Ui::from_toml(source, Size::new(100.0, 100.0));
        let mut hundred = Ui::from_toml(source, Size::new(100.0, 100.0));
        let box_sixty = sixty.document().find("box").unwrap();
        let box_hundred = hundred.document().find("box").unwrap();
        let spring_sixty = sixty.document().find("spring").unwrap();
        let spring_hundred = hundred.document().find("spring").unwrap();
        sixty.pointer_move(Point::new(10.0, 30.0));
        hundred.pointer_move(Point::new(10.0, 30.0));
        for _ in 0..30 {
            sixty.advance(1.0 / 60.0);
        }
        for _ in 0..72 {
            hundred.advance(1.0 / 144.0);
        }
        let opacity_sixty = sixty.resolved(box_sixty).unwrap().style.opacity;
        let opacity_hundred = hundred.resolved(box_hundred).unwrap().style.opacity;
        assert!((opacity_sixty - 0.5).abs() < 1e-3);
        assert!((opacity_sixty - opacity_hundred).abs() < 1e-4);
        let spring_sixty_opacity = sixty.resolved(spring_sixty).unwrap().style.opacity;
        let spring_hundred_opacity = hundred.resolved(spring_hundred).unwrap().style.opacity;
        assert!((spring_sixty_opacity - spring_hundred_opacity).abs() < 1e-4);
        assert!((sixty.motion_time() - 0.5).abs() < 1e-3);
        assert!((hundred.motion_time() - 0.5).abs() < 1e-3);
    }

    #[test]
    fn keyframe_animation_controls_pause_resume_seek_and_rate() {
        let source = r##"
            [data]
            ended = 0
            last = ""

            [actions.finished]
            add = { path = "ended", by = 1 }
            set = { path = "last", value = "{event.name}" }

            [animations.slide]
            duration_ms = 200
            easing = "linear"
            keyframes = [
                { at = 0.0, opacity = 0.0 },
                { at = 1.0, opacity = 1.0 },
            ]

            [ui]
            width = 100
            height = 100
            direction = "column"

            [[ui.children]]
            name = "target"
            width = 40
            height = 20
            opacity = 1
            background = "#000000"
            on_animation_end = "finished"
        "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let target = ui.document().find("target").unwrap();
        assert!(!ui.pause_animation(target));
        assert!(!ui.resume_animation(target));
        assert_eq!(ui.animation_paused(target), None);
        assert_eq!(ui.animation_rate(target), None);
        assert_eq!(ui.animation_time(target), None);
        assert!(ui.play_animation(target, "slide"));
        assert_eq!(ui.resolved(target).unwrap().style.opacity, 0.0);
        assert_eq!(ui.animation_paused(target), Some(false));
        assert_eq!(ui.animation_rate(target), Some(1.0));
        assert_eq!(ui.animation_time(target), Some(0.0));
        ui.advance(0.05);
        assert!((ui.resolved(target).unwrap().style.opacity - 0.25).abs() < 0.002);
        assert!(ui.pause_animation(target));
        assert!(!ui.pause_animation(target));
        assert_eq!(ui.animation_paused(target), Some(true));
        assert!(!ui.is_animating());
        assert!(!ui.advance(0.1));
        assert!((ui.resolved(target).unwrap().style.opacity - 0.25).abs() < 0.002);
        assert!((ui.animation_time(target).unwrap() - 50.0).abs() < 1e-3);
        assert!(ui.resume_animation(target));
        assert!(!ui.resume_animation(target));
        assert!(ui.is_animating());
        assert!(ui.set_animation_rate(target, 2.0));
        assert!(!ui.set_animation_rate(target, 2.0));
        assert_eq!(ui.animation_rate(target), Some(2.0));
        ui.advance(0.05);
        assert!((ui.animation_time(target).unwrap() - 150.0).abs() < 1e-3);
        assert!((ui.resolved(target).unwrap().style.opacity - 0.75).abs() < 0.002);
        assert!(ui.seek_animation(target, 50.0));
        assert!((ui.resolved(target).unwrap().style.opacity - 0.25).abs() < 0.002);
        assert!(ui.pause_animation(target));
        assert!(!ui.seek_animation(target, 50.0));
        assert!(ui.seek_animation(target, 400.0));
        assert_eq!(ui.resolved(target).unwrap().style.opacity, 1.0);
        assert_eq!(ui.animation_time(target), None);
        assert_eq!(ui.animation_paused(target), None);
        assert_eq!(ui.animation_rate(target), None);
        assert!(!ui.is_animating());
        assert_eq!(ui.store().expect(&Path::parse("ended")).as_int(), 1);
        assert_eq!(ui.store().expect(&Path::parse("last")).as_text(), "slide");
        assert!(!ui.seek_animation(target, 0.0));
        assert!(!ui.set_animation_rate(target, 2.0));
        assert!(!ui.pause_animation(target));
    }

    #[test]
    fn reduced_motion_converges_keyframe_controls_and_fires_finite_end_events() {
        let source = r##"
            [data]
            ended = 0
            last = ""

            [actions.finished]
            add = { path = "ended", by = 1 }
            set = { path = "last", value = "{event.name}" }

            [animations.finite]
            duration_ms = 200
            easing = "linear"
            keyframes = [
                { at = 0.0, opacity = 0.0 },
                { at = 1.0, opacity = 1.0 },
            ]

            [animations.loop]
            duration_ms = 100
            easing = "linear"
            iterations = "infinite"
            keyframes = [
                { at = 0.0, translate_x = 0.0 },
                { at = 1.0, translate_x = 40.0 },
            ]

            [ui]
            width = 100
            height = 100
            direction = "column"

            [[ui.children]]
            name = "finite"
            width = 40
            height = 20
            opacity = 1
            background = "#000000"
            animation = "finite"
            on_animation_end = "finished"

            [[ui.children]]
            name = "loop"
            width = 40
            height = 20
            background = "#000000"
            animation = "loop"
            on_animation_end = "finished"
        "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let finite = ui.document().find("finite").unwrap();
        let looping = ui.document().find("loop").unwrap();
        assert_eq!(ui.resolved(finite).unwrap().style.opacity, 0.0);
        assert_eq!(ui.resolved(looping).unwrap().style.translate_x, 0.0);
        assert!(ui.pause_animation(finite));
        ui.advance(0.05);
        assert_eq!(ui.resolved(finite).unwrap().style.opacity, 0.0);
        assert!(ui.animation_time(finite).unwrap().abs() < 1e-3);
        assert!(ui.is_animating());
        ui.set_reduce_motion(true);
        assert_eq!(ui.resolved(finite).unwrap().style.opacity, 1.0);
        assert_eq!(ui.resolved(looping).unwrap().style.translate_x, 40.0);
        assert!(!ui.is_animating());
        assert_eq!(ui.store().expect(&Path::parse("ended")).as_int(), 1);
        assert_eq!(ui.store().expect(&Path::parse("last")).as_text(), "finite");
        assert_eq!(ui.animation_time(finite), None);
        ui.set_reduce_motion(false);
        assert!(!ui.is_animating());
        assert_eq!(ui.store().expect(&Path::parse("ended")).as_int(), 1);
        ui.set_reduce_motion(true);
        assert!(ui.play_animation(finite, "finite"));
        assert_eq!(ui.resolved(finite).unwrap().style.opacity, 1.0);
        assert_eq!(ui.store().expect(&Path::parse("ended")).as_int(), 2);
        assert_eq!(ui.store().expect(&Path::parse("last")).as_text(), "finite");
        assert!(!ui.is_animating());
        ui.set_reduce_motion(false);
        assert!(ui.play_animation(looping, "loop"));
        ui.advance(0.05);
        assert!((ui.resolved(looping).unwrap().style.translate_x - 20.0).abs() < 0.01);
        ui.set_reduce_motion(true);
        assert_eq!(ui.resolved(looping).unwrap().style.translate_x, 40.0);
        assert_eq!(ui.store().expect(&Path::parse("ended")).as_int(), 2);
        assert!(!ui.is_animating());
    }

    #[test]
    fn cubic_bezier_steps_and_transition_delay_apply_across_controls() {
        let source = r##"
            [animations.curved]
            duration_ms = 100
            easing = "cubic_bezier(0.25, 0.1, 0.25, 1.0)"
            keyframes = [
                { at = 0.0, translate_x = 0.0 },
                { at = 1.0, translate_x = 100.0 },
            ]

            [animations.stepped]
            duration_ms = 100
            easing = { steps = 4, position = "jump_start" }
            keyframes = [
                { at = 0.0, translate_x = 0.0 },
                { at = 1.0, translate_x = 100.0 },
            ]

            [animations.linear_table]
            duration_ms = 100
            easing = { cubic_bezier = [0.0, 0.0, 1.0, 1.0] }
            keyframes = [
                { at = 0.0, translate_x = 0.0 },
                { at = 1.0, translate_x = 100.0 },
            ]

            [ui]
            width = 100
            height = 100
            direction = "column"

            [[ui.children]]
            name = "curve"
            width = 40
            height = 20
            background = "#000000"

            [[ui.children]]
            name = "step"
            width = 40
            height = 20
            background = "#000000"

            [[ui.children]]
            name = "linear"
            width = 40
            height = 20
            background = "#000000"

            [[ui.children]]
            name = "button"
            width = 80
            height = 20
            pointer = true
            transition = { delay_ms = 50, duration_ms = 100, easing = "linear" }
            background = "#000000"

            [ui.children.states.hover]
            background = "#ffffff"
        "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let curve = ui.document().find("curve").unwrap();
        let step = ui.document().find("step").unwrap();
        let linear = ui.document().find("linear").unwrap();
        let button = ui.document().find("button").unwrap();
        assert!(ui.play_animation(curve, "curved"));
        ui.advance(0.05);
        assert!((ui.resolved(curve).unwrap().style.translate_x - 80.2403).abs() < 0.01);
        ui.advance(0.05);
        assert_eq!(ui.resolved(curve).unwrap().style.translate_x, 100.0);
        assert!(!ui.is_animating());
        assert!(ui.play_animation(step, "stepped"));
        assert_eq!(ui.resolved(step).unwrap().style.translate_x, 0.0);
        ui.advance(0.024);
        assert!((ui.resolved(step).unwrap().style.translate_x - 25.0).abs() < 0.01);
        ui.advance(0.001);
        assert!((ui.resolved(step).unwrap().style.translate_x - 50.0).abs() < 0.01);
        ui.advance(0.1);
        assert_eq!(ui.resolved(step).unwrap().style.translate_x, 100.0);
        assert!(ui.play_animation(linear, "linear_table"));
        ui.advance(0.05);
        assert!((ui.resolved(linear).unwrap().style.translate_x - 50.0).abs() < 0.01);
        ui.advance(0.05);
        assert!(!ui.is_animating());
        ui.pointer_move(Point::new(10.0, 70.0));
        assert_eq!(ui.hovered(), Some(button));
        assert!(ui.is_animating());
        let black = ui
            .resolved(button)
            .unwrap()
            .style
            .background
            .solid_color()
            .unwrap()
            .to_rgba8();
        assert_eq!(black[0], 0);
        ui.advance(0.04);
        assert_eq!(
            ui.resolved(button)
                .unwrap()
                .style
                .background
                .solid_color()
                .unwrap()
                .to_rgba8()[0],
            0
        );
        ui.advance(0.06);
        let middle = ui
            .resolved(button)
            .unwrap()
            .style
            .background
            .solid_color()
            .unwrap()
            .to_rgba8()[0];
        assert!(middle > 0 && middle < 255);
        assert!(ui.is_animating());
        ui.advance(0.05);
        assert_eq!(
            ui.resolved(button)
                .unwrap()
                .style
                .background
                .solid_color()
                .unwrap()
                .to_rgba8(),
            [255, 255, 255, 255]
        );
        assert!(!ui.is_animating());
    }

    #[test]
    fn keyboard_focus_ring_renders_and_pointer_hides_it() {
        let source = r##"
            [ui]
            width = 100
            height = 100
            background = "#000000"

            [[ui.children]]
            name = "button"
            position = "absolute"
            left = 10
            top = 10
            width = 40
            height = 20
            focusable = true
            pointer = true
            background = "#112233"
            focus_ring_color = "#ff0000"
            focus_ring_width = 3
            focus_ring_offset = 4
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        assert!(
            !ui.scene()
                .instances()
                .iter()
                .any(|instance| instance.border_widths == [3.0; 4])
        );
        let tab = KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed);
        assert!(matches!(ui.key(tab), Some(UiEvent::FocusChanged(Some(_)))));
        assert!(ui.focus_visible());
        let ring = ui
            .scene()
            .instances()
            .iter()
            .find(|instance| instance.border_widths == [3.0; 4])
            .expect("the focus ring draws on keyboard focus");
        assert_eq!(ring.shape, [6.0, 6.0, 48.0, 28.0]);
        assert!(ring.border_top[0] > 0.9 && ring.border_top[1] < 0.05);
        assert_eq!(ring.color[3], 0.0);
        ui.pointer_down(Point::new(20.0, 20.0));
        assert!(!ui.focus_visible());
        assert!(
            !ui.scene()
                .instances()
                .iter()
                .any(|instance| instance.border_widths == [3.0; 4])
        );
    }

    #[test]
    fn color_scheme_switches_theme_tokens() {
        let source = r##"
            [theme]
            accent = "#112233"

            [themes.dark]
            accent = "#ffffff"

            [ui]
            width = 40
            height = 40
            background = "$accent"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(40.0, 40.0));
        let root = ui.document().root();
        assert_eq!(ui.color_scheme(), ColorScheme::Light);
        let color = ui
            .resolved(root)
            .unwrap()
            .style
            .background
            .solid_color()
            .expect("the root theme background is solid");
        assert_eq!(color.to_rgba8(), [0x11, 0x22, 0x33, 0xff]);
        let generation = ui.generation();
        assert!(ui.set_color_scheme(ColorScheme::Dark));
        assert!(ui.generation() > generation);
        let color = ui
            .resolved(root)
            .unwrap()
            .style
            .background
            .solid_color()
            .expect("the dark theme background is solid");
        assert_eq!(color.to_rgba8(), [0xff, 0xff, 0xff, 0xff]);
        assert!(!ui.set_color_scheme(ColorScheme::Dark));
    }

    #[test]
    fn high_contrast_theme_variants_compose_with_color_scheme() {
        let source = r##"
            [theme]
            accent = "#112233"

            [themes.dark]
            accent = "#eeeeee"

            [themes.light_high_contrast]
            accent = "#ffff00"

            [themes.dark_high_contrast]
            accent = "#00ffff"

            [ui]
            width = 40
            height = 40
            background = "$accent"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(40.0, 40.0));
        let root = ui.document().root();
        let accent = |ui: &Ui| {
            ui.resolved(root)
                .unwrap()
                .style
                .background
                .solid_color()
                .expect("the root theme background is solid")
                .to_rgba8()
        };
        assert!(!ui.high_contrast());
        assert_eq!(accent(&ui), [0x11, 0x22, 0x33, 0xff]);
        assert!(ui.set_high_contrast(true));
        assert!(ui.high_contrast());
        assert_eq!(accent(&ui), [0xff, 0xff, 0x00, 0xff]);
        assert!(ui.set_color_scheme(ColorScheme::Dark));
        assert_eq!(accent(&ui), [0x00, 0xff, 0xff, 0xff]);
        assert!(ui.set_high_contrast(false));
        assert_eq!(accent(&ui), [0xee, 0xee, 0xee, 0xff]);
        assert!(!ui.set_high_contrast(false));
    }

    #[test]
    fn i18n_formats_templates_and_switches_locale_preserving_focus() {
        let source = r##"
            [data]
            name = "Ada"
            count = 1234
            date = 2026-01-15
            field_text = ""

            [i18n]
            default = "en-US"

            [i18n.messages."en-US"]
            greeting = "Hello, { $name }!"

            [i18n.messages."zh-CN"]
            greeting = "你好，{ $name }！"
            spes-validation-required = "必填"
            spes-date-choose = "选择日期"

            [ui]
            width = 400
            height = 300
            direction = "column"

            [[ui.children]]
            name = "label"
            text = "{@greeting name=name}"
            width = 200
            height = 20

            [[ui.children]]
            name = "amount"
            text = "{count|number}"
            width = 200
            height = 20

            [[ui.children]]
            name = "day"
            text = "{date|date:long}"
            width = 200
            height = 20

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{field_text}"
            label = "Name"
            validate = { required = true }
            focusable = true
            width = 160
            height = 24

            [[ui.children]]
            name = "button"
            role = "button"
            label = "Action"
            focusable = true
            pointer = true
            width = 80
            height = 24

            [[ui.children]]
            name = "birthday"
            role = "date_input"
            value = "{date}"
            focusable = true
            width = 160
            height = 24
        "##;
        let mut ui = Ui::from_toml(source, Size::new(400.0, 300.0));
        let label = ui.document().find("label").unwrap();
        let amount = ui.document().find("amount").unwrap();
        let day = ui.document().find("day").unwrap();
        let field = ui.document().find("field").unwrap();
        let button = ui.document().find("button").unwrap();
        let birthday = ui.document().find("birthday").unwrap();
        assert_eq!(ui.locale().as_str(), "en-US");
        assert_eq!(
            ui.resolved(label).unwrap().text.as_deref(),
            Some("Hello, Ada!")
        );
        assert_eq!(ui.resolved(amount).unwrap().text.as_deref(), Some("1,234"));
        assert_eq!(
            ui.resolved(day).unwrap().text.as_deref(),
            Some("January 15, 2026")
        );
        assert_eq!(ui.validation_error(field), Some("value is required"));

        ui.set_focus(Some(button));
        assert!(ui.set_locale(spes_locale::Locale::parse("zh-CN")));
        assert!(!ui.set_locale(spes_locale::Locale::parse("zh-CN")));
        assert_eq!(ui.locale().as_str(), "zh-CN");
        assert_eq!(ui.focused(), Some(button));
        assert_eq!(
            ui.resolved(label).unwrap().text.as_deref(),
            Some("你好，Ada！")
        );
        assert_ne!(
            ui.resolved(day).unwrap().text.as_deref(),
            Some("January 15, 2026")
        );
        assert_eq!(ui.validation_error(field), Some("必填"));
        ui.set_focus(Some(birthday));
        ui.key(KeyInput::new(
            Key::Named(NamedKey::ArrowDown),
            KeyState::Pressed,
        ));
        assert!(ui.date_open());
        let semantics = ui.semantics();
        let dialog = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::Dialog)
            .expect("the calendar dialog is semantic");
        assert_eq!(dialog.label.as_deref(), Some("选择日期"));
        assert!(ui.set_locale(spes_locale::Locale::parse("de-DE")));
        assert_eq!(ui.focused(), Some(birthday));
        assert_eq!(
            ui.resolved(label).unwrap().text.as_deref(),
            Some("Hello, Ada!")
        );
        assert_eq!(ui.resolved(amount).unwrap().text.as_deref(), Some("1.234"));
        let semantics = ui.semantics();
        let dialog = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::Dialog)
            .expect("the calendar dialog rebuilds for the new locale");
        assert_eq!(dialog.label.as_deref(), Some("Choose date"));
    }

    #[test]
    fn tab_order_roving_focus_autofocus_and_access_keys() {
        let source = r##"
            [data]
            choice_a = false
            choice_b = false
            tab_one = true
            tab_two = false
            clicks = 0

            [actions]
            bump = { add = { path = "clicks", by = 1 } }

            [ui]
            width = 400
            height = 300

            [[ui.children]]
            name = "auto"
            role = "button"
            label = "Auto"
            focusable = true
            autofocus = true
            access_key = "A"
            on_click = "bump"
            pointer = true
            width = 80
            height = 20

            [[ui.children]]
            name = "positive_two"
            role = "button"
            label = "Two"
            focusable = true
            tab_index = 2
            width = 80
            height = 20

            [[ui.children]]
            name = "normal"
            role = "button"
            label = "Normal"
            focusable = true
            width = 80
            height = 20

            [[ui.children]]
            name = "positive_one"
            role = "button"
            label = "One"
            focusable = true
            tab_index = 1
            width = 80
            height = 20

            [[ui.children]]
            name = "skipped"
            role = "button"
            label = "Skipped"
            focusable = true
            tab_index = -1
            width = 80
            height = 20

            [[ui.children]]
            name = "radios"
            role = "radio_group"
            direction = "row"
            width = 200
            height = 30

            [[ui.children.children]]
            name = "radio_a"
            role = "radio"
            checked = "{choice_a}"
            focusable = true
            on_change = "bump"
            width = 30
            height = 30

            [[ui.children.children]]
            name = "radio_b"
            role = "radio"
            checked = "{choice_b}"
            focusable = true
            on_change = "bump"
            width = 30
            height = 30

            [[ui.children]]
            name = "tabs"
            role = "tab_list"
            direction = "row"
            width = 200
            height = 30

            [[ui.children.children]]
            name = "tab_one"
            role = "tab"
            selected = "{tab_one}"
            focusable = true
            width = 60
            height = 30

            [[ui.children.children]]
            name = "tab_two"
            role = "tab"
            selected = "{tab_two}"
            focusable = true
            width = 60
            height = 30
        "##;
        let mut ui = Ui::from_toml(source, Size::new(400.0, 300.0));
        let auto = ui.document().find("auto").unwrap();
        let positive_one = ui.document().find("positive_one").unwrap();
        let positive_two = ui.document().find("positive_two").unwrap();
        let normal = ui.document().find("normal").unwrap();
        let skipped = ui.document().find("skipped").unwrap();
        let radio_a = ui.document().find("radio_a").unwrap();
        let radio_b = ui.document().find("radio_b").unwrap();
        let tab_one = ui.document().find("tab_one").unwrap();
        let tab_two = ui.document().find("tab_two").unwrap();
        let tab = KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed);
        assert_eq!(ui.focused(), Some(auto));

        let alt_a = KeyInput::new(Key::Character("a".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                alt: true,
                ..Modifiers::default()
            },
        );
        assert_eq!(ui.key(alt_a), Some(UiEvent::Click(auto)));
        assert_eq!(ui.store().expect(&Path::parse("clicks")).as_int(), 1);

        ui.set_focus(None);
        assert_eq!(
            ui.key(tab.clone()),
            Some(UiEvent::FocusChanged(Some(positive_one)))
        );
        assert_eq!(
            ui.key(tab.clone()),
            Some(UiEvent::FocusChanged(Some(positive_two)))
        );
        assert_eq!(ui.key(tab.clone()), Some(UiEvent::FocusChanged(Some(auto))));
        assert_eq!(
            ui.key(tab.clone()),
            Some(UiEvent::FocusChanged(Some(normal)))
        );
        assert_eq!(
            ui.key(tab.clone()),
            Some(UiEvent::FocusChanged(Some(radio_a)))
        );
        assert_eq!(
            ui.key(tab.clone()),
            Some(UiEvent::FocusChanged(Some(tab_one)))
        );
        assert_eq!(
            ui.key(tab.clone()),
            Some(UiEvent::FocusChanged(Some(positive_one)))
        );
        let shift_tab =
            KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed).with_modifiers(Modifiers {
                shift: true,
                ..Modifiers::default()
            });
        assert_eq!(
            ui.key(shift_tab),
            Some(UiEvent::FocusChanged(Some(tab_one)))
        );

        assert_eq!(
            ui.key(tab.clone()),
            Some(UiEvent::FocusChanged(Some(positive_one)))
        );
        ui.set_focus(Some(radio_a));
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowRight),
                KeyState::Pressed
            )),
            Some(UiEvent::FocusChanged(Some(radio_b)))
        );
        assert!(ui.store().expect(&Path::parse("choice_b")).as_bool());
        assert!(!ui.store().expect(&Path::parse("choice_a")).as_bool());
        assert_eq!(ui.focused(), Some(radio_b));
        ui.set_focus(Some(tab_one));
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowRight),
                KeyState::Pressed
            )),
            Some(UiEvent::FocusChanged(Some(tab_two)))
        );
        assert!(ui.store().expect(&Path::parse("tab_two")).as_bool());
        assert!(!ui.store().expect(&Path::parse("tab_one")).as_bool());
        ui.set_focus(Some(skipped));
        assert_eq!(ui.focused(), Some(skipped));
        assert_eq!(ui.key(tab), Some(UiEvent::FocusChanged(Some(positive_one))));
    }

    #[test]
    fn window_actions_and_drop_targets_route_through_hit_testing() {
        let source = r##"
            [window]
            title = "Count {dropped}"
            icon = "app-icon"

            [data]
            dropped = false

            [actions.mark_dropped]
            set = { path = "dropped", value = true }

            [ui]
            width = 200
            height = 100
            background = "#000000"

            [[ui.children]]
            name = "titlebar"
            position = "absolute"
            left = 0
            top = 0
            width = 200
            height = 24
            window_action = "drag"
            cursor = "grab"

            [[ui.children]]
            name = "close"
            position = "absolute"
            left = 170
            top = 0
            width = 30
            height = 24
            pointer = true
            cursor = "pointer"
            window_action = "close"

            [[ui.children]]
            name = "zone"
            position = "absolute"
            left = 40
            top = 40
            width = 80
            height = 40
            background = "#123456"
            drop_target = true
            on_drop = "mark_dropped"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 100.0));
        ui.define_image(
            "app-icon",
            ImageSource::Raster(spes_image::ImageData::new(1, 1, vec![255, 0, 0, 255])),
        );
        assert_eq!(ui.window_title().as_deref(), Some("Count false"));
        assert_eq!(
            ui.window_icon().map(|icon| (icon.width(), icon.height())),
            Some((1, 1))
        );
        assert_eq!(ui.cursor_at(Point::new(10.0, 10.0)), CursorStyle::Grab);
        assert_eq!(ui.cursor_at(Point::new(180.0, 10.0)), CursorStyle::Pointer);
        assert_eq!(ui.cursor_at(Point::new(60.0, 60.0)), CursorStyle::Default);
        assert_eq!(
            ui.window_action_at(Point::new(10.0, 10.0)),
            WindowAction::Drag
        );
        assert_eq!(
            ui.window_action_at(Point::new(180.0, 10.0)),
            WindowAction::Close
        );
        assert_eq!(
            ui.window_action_at(Point::new(60.0, 60.0)),
            WindowAction::None
        );
        let data = TransferData::from_text("hello");
        let allowed = DropEffect::COPY | DropEffect::MOVE;
        let effect = ui.drag_hover(Point::new(60.0, 60.0), &data, allowed);
        assert_eq!(effect, DropEffect::COPY);
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::DragOver {
                target: Some(_),
                effect: DropEffect::COPY
            }
        )));
        let effect = ui.drop_data(Point::new(60.0, 60.0), data, allowed);
        assert_eq!(effect, DropEffect::COPY);
        assert!(ui.store().expect(&Path::parse("dropped")).as_bool());
        assert_eq!(ui.window_title().as_deref(), Some("Count true"));
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::Drop {
                target: Some(_),
                effect: DropEffect::COPY,
                ..
            }
        )));
        let invalid = TransferData::from_text("bad\0content");
        assert_eq!(
            ui.drop_data(Point::new(60.0, 60.0), invalid, allowed),
            DropEffect::NONE
        );
    }

    #[test]
    fn paste_validation_and_rich_selection_transfer() {
        let source = r##"
            [data]
            text = "Hello"

            [ui]
            width = 120
            height = 40

            [[ui.children]]
            name = "field"
            role = "text_input"
            position = "absolute"
            left = 0
            top = 0
            width = 120
            height = 40
            text = "{text}"
            pointer = true
            "##;
        let mut ui = Ui::from_toml(source, Size::new(120.0, 40.0));
        let field = ui.document().find("field").expect("the field exists");
        ui.set_focus(Some(field));
        assert_eq!(
            ui.paste_transfer(&TransferData::from_text("A\r\nB")),
            Ok(true)
        );
        assert_eq!(
            ui.resolved(field).unwrap().text.as_deref(),
            Some("HelloA B")
        );
        assert_eq!(
            ui.paste_transfer(&TransferData::from_text("bad\0content")),
            Err(spes_transfer::TransferError::NulByte)
        );
        assert_eq!(
            ui.resolved(field).unwrap().text.as_deref(),
            Some("HelloA B")
        );
        assert!(ui.select_all());
        assert!(ui.style_selection(spes_document::TextStylePatch {
            weight: Some(700),
            ..spes_document::TextStylePatch::default()
        }));
        let transfer = ui
            .selection_transfer()
            .expect("the selected rich text transfers");
        let html = transfer.html().expect("rich transfer has HTML");
        assert!(html.contains("font-weight:700"), "{html}");
        let markdown = transfer.markdown().expect("rich transfer has Markdown");
        assert!(markdown.contains("**HelloA B"), "{markdown}");
    }

    #[test]
    fn declarative_menus_navigate_invoke_shortcuts_and_open_from_nodes() {
        let source = r##"
            app_menu = "tools"

            [data]
            count = 0
            flag = true
            can_dec = true

            [actions]
            increment = { add = { path = "count", by = 1 } }
            decrement = { add = { path = "count", by = -1 } }
            toggle_flag = { toggle = "flag" }

            [menus.tools]
            items = [
              { label = "Increment", action = "increment", shortcut = "Ctrl+I", enabled = "{can_dec}" },
              { label = "Disabled", action = "decrement", enabled = false },
              { separator = true },
              { label = "More", items = [
                { label = "Decrement", action = "decrement", enabled = "{can_dec}" },
                { label = "Toggle", action = "toggle_flag", checked = "{flag}" },
              ] },
            ]

            [ui]
            width = 300
            height = 200

            [[ui.children]]
            name = "open"
            pointer = true
            focusable = true
            position = "absolute"
            left = 10
            top = 10
            width = 80
            height = 30
            menu = "tools"

            [[ui.children]]
            name = "area"
            pointer = true
            position = "absolute"
            left = 10
            top = 60
            width = 200
            height = 100
            context_menu = "tools"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(300.0, 200.0));
        let state = ui.menu_state("tools").expect("the menu resolves");
        assert_eq!(state.items.len(), 4);
        assert_eq!(ui.document().app_menu(), Some("tools"));
        assert_eq!(ui.app_menu_state(), Some(state.clone()));
        let spes_document::ResolvedMenuEntry::Item(first) = &state.items[0] else {
            panic!("the first entry is an item");
        };
        assert_eq!(first.label, "Increment");
        assert!(first.enabled);
        assert_eq!(first.shortcut, Some(KeyChord::parse("Ctrl+I")));
        let spes_document::ResolvedMenuEntry::Submenu(submenu) = &state.items[3] else {
            panic!("the last entry is a submenu");
        };
        let spes_document::ResolvedMenuEntry::Item(toggle) = &submenu.items[1] else {
            panic!("the toggle entry is an item");
        };
        assert_eq!(toggle.checked, Some(true));
        let menu_nodes = ui.document().preorder().len();
        let ctrl_i = KeyInput::new(Key::Character("i".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        ui.key(ctrl_i);
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 1);
        assert!(ui.open_menu("tools", Point::new(20.0, 20.0)));
        assert!(ui.menu_open());
        assert!(ui.document().preorder().len() > menu_nodes);
        ui.key(KeyInput::new(
            Key::Named(NamedKey::Enter),
            KeyState::Pressed,
        ));
        assert!(!ui.menu_open());
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 2);
        assert_eq!(ui.document().preorder().len(), menu_nodes);
        assert!(ui.open_context_menu(Point::new(50.0, 80.0)));
        assert!(ui.menu_open());
        ui.key(KeyInput::new(
            Key::Named(NamedKey::ArrowDown),
            KeyState::Pressed,
        ));
        ui.key(KeyInput::new(
            Key::Named(NamedKey::ArrowRight),
            KeyState::Pressed,
        ));
        ui.key(KeyInput::new(
            Key::Named(NamedKey::Enter),
            KeyState::Pressed,
        ));
        assert!(!ui.menu_open());
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 1);
        let open = ui.document().find("open").unwrap();
        ui.pointer_event(PointerEvent::mouse(
            PointerPhase::Started,
            Point::new(20.0, 20.0),
        ));
        ui.pointer_event(PointerEvent::mouse(
            PointerPhase::Ended,
            Point::new(20.0, 20.0),
        ));
        assert!(ui.menu_open());
        assert!(ui.focused().is_some());
        assert_ne!(ui.focused(), Some(open));
        ui.pointer_event(PointerEvent::mouse(
            PointerPhase::Started,
            Point::new(280.0, 180.0),
        ));
        ui.pointer_event(PointerEvent::mouse(
            PointerPhase::Ended,
            Point::new(280.0, 180.0),
        ));
        assert!(!ui.menu_open());
        assert_eq!(ui.document().preorder().len(), menu_nodes);
    }

    fn semantic_label(ui: &Ui, id: NodeId) -> Option<String> {
        ui.semantics()
            .nodes
            .into_iter()
            .find(|node| node.id == id)
            .and_then(|node| node.label)
    }

    fn menu_roles(ui: &Ui, role: Role) -> Vec<crate::SemanticsNode> {
        ui.semantics()
            .nodes
            .into_iter()
            .filter(|node| node.role == role)
            .collect()
    }

    fn menu_panel_item(ui: &Ui, label: &str) -> crate::SemanticsNode {
        let semantics = ui.semantics();
        let by_id: HashMap<crate::SemanticId, &crate::SemanticsNode> =
            semantics.nodes.iter().map(|node| (node.id, node)).collect();
        semantics
            .nodes
            .iter()
            .find(|node| {
                if node.role != Role::MenuItem || node.label.as_deref() != Some(label) {
                    return false;
                }
                let mut parent = node.parent;
                while let Some(id) = parent {
                    let Some(ancestor) = by_id.get(&id) else {
                        return false;
                    };
                    if ancestor.role == Role::Menu {
                        return true;
                    }
                    parent = ancestor.parent;
                }
                false
            })
            .cloned()
            .unwrap_or_else(|| panic!("the menu panel row {label:?} exists"))
    }

    #[test]
    fn menus_expand_on_hover_mnemonics_scroll_icons_and_client_bar() {
        let source = r##"
            app_menu = "main"

            [data]
            count = 0

            [actions]
            increment = { add = { path = "count", by = 1 } }
            reset = { set = { path = "count", value = 0 } }

            [menus.main]
            items = [
              { label = "&File", icon = "file-icon", items = [
                { label = "&New", action = "increment", icon = "new-icon" },
                { label = "&Quit", action = "reset" },
              ] },
              { label = "&Edit", items = [
                { label = "&Reset", action = "reset" },
              ] },
            ]

            [menus.long]
            items = [
              { label = "Alpha", action = "increment" },
              { label = "Bravo", action = "increment" },
              { label = "Charlie", action = "increment" },
              { label = "Delta", action = "increment" },
              { label = "Echo", action = "increment" },
              { label = "Foxtrot", action = "increment" },
              { label = "Golf", action = "increment" },
              { label = "Hotel", action = "increment" },
              { label = "India", action = "increment" },
              { label = "Juliet", action = "increment" },
              { label = "Kilo", action = "increment" },
              { label = "Lima", action = "increment" },
            ]

            [ui]
            width = 300
            height = 180

            [[ui.children]]
            name = "open"
            pointer = true
            position = "absolute"
            left = 10
            top = 10
            width = 80
            height = 30
            menu = "main"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(300.0, 180.0));
        for name in ["file-icon", "new-icon"] {
            ui.define_image(
                name,
                ImageSource::Raster(spes_image::ImageData::new(1, 1, vec![255, 255, 255, 255])),
            );
        }
        let state = ui.menu_state("main").expect("the main menu resolves");
        let spes_document::ResolvedMenuEntry::Submenu(file) = &state.items[0] else {
            panic!("the first entry is the File submenu");
        };
        assert_eq!(file.icon.as_deref(), Some("file-icon"));
        let spes_document::ResolvedMenuEntry::Item(new) = &file.items[0] else {
            panic!("the first File entry is an item");
        };
        assert_eq!(new.label, "&New");
        assert_eq!(spes_document::menu_label_plain(&new.label), "New");
        assert_eq!(spes_document::menu_mnemonic(&new.label), Some('N'));
        assert_eq!(new.icon.as_deref(), Some("new-icon"));
        ui.set_client_menu_bar(true);
        assert!(ui.client_menu_bar_visible());
        let bars = menu_roles(&ui, Role::MenuBar);
        assert_eq!(bars.len(), 1);
        assert!(bars[0].bounds.size.height > 0.0);
        let bar_labels: Vec<String> = ui
            .semantics()
            .nodes
            .into_iter()
            .filter(|node| node.role == Role::MenuItem)
            .filter_map(|node| node.label)
            .collect();
        assert_eq!(bar_labels, vec!["File".to_string(), "Edit".to_string()]);
        let alt_f = KeyInput::new(Key::Character("f".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                alt: true,
                ..Modifiers::default()
            },
        );
        ui.key(alt_f);
        assert!(ui.menu_open());
        let file_bar = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == Role::MenuItem && node.label.as_deref() == Some("File"))
            .expect("the File bar entry exists");
        assert_eq!(file_bar.expanded, Some(true));
        let menu_labels: Vec<String> = ui
            .semantics()
            .nodes
            .into_iter()
            .filter(|node| node.role == Role::MenuItem)
            .filter_map(|node| node.label)
            .collect();
        assert!(menu_labels.contains(&"New".to_string()));
        assert!(ui.document().preorder().into_iter().any(|id| {
            ui.resolved(id)
                .expect("nodes resolve")
                .style
                .background
                .layers()
                .iter()
                .any(|layer| {
                    matches!(
                        layer,
                        spes_document::BackgroundLayer::Image(image) if image.source == "new-icon"
                    )
                })
        }));
        let alt_n = KeyInput::new(Key::Character("n".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                alt: true,
                ..Modifiers::default()
            },
        );
        ui.key(alt_n);
        assert!(!ui.menu_open());
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 1);
        assert!(ui.open_menu_bar());
        assert!(ui.menu_open());
        ui.key(KeyInput::new(
            Key::Named(NamedKey::Escape),
            KeyState::Pressed,
        ));
        assert!(!ui.menu_open());
        assert!(ui.open_menu("main", Point::new(60.0, 40.0)));
        assert!(ui.menu_open());
        let file_row = menu_panel_item(&ui, "File");
        let center = Point::new(
            file_row.bounds.origin.x + file_row.bounds.size.width / 2.0,
            file_row.bounds.origin.y + file_row.bounds.size.height / 2.0,
        );
        ui.pointer_move(center);
        assert!(ui.is_animating());
        assert_eq!(menu_roles(&ui, Role::Menu).len(), 1);
        ui.advance(0.06);
        assert_eq!(menu_roles(&ui, Role::Menu).len(), 1);
        ui.advance(0.08);
        assert_eq!(menu_roles(&ui, Role::Menu).len(), 2);
        assert_eq!(menu_panel_item(&ui, "File").expanded, Some(true));
        assert_eq!(
            ui.focused().and_then(|id| semantic_label(&ui, id)),
            Some("New".to_string())
        );
        let alt_q = KeyInput::new(Key::Character("q".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                alt: true,
                ..Modifiers::default()
            },
        );
        ui.key(alt_q);
        assert!(!ui.menu_open());
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 0);
        assert!(ui.open_menu("long", Point::new(40.0, 30.0)));
        let scroll_menu = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.scrollable && node.scroll_limit.height > 0.0)
            .expect("the long menu scrolls");
        let scroll_id = scroll_menu
            .id
            .node()
            .expect("a menu node is a document node");
        assert!(scroll_menu.scroll_limit.height > 0.0);
        ui.key(KeyInput::new(Key::Named(NamedKey::End), KeyState::Pressed));
        assert_eq!(
            ui.focused().and_then(|id| semantic_label(&ui, id)),
            Some("Lima".to_string())
        );
        let end_offset = ui
            .scroll_offset(scroll_id)
            .expect("the menu scroll exists")
            .y;
        assert!(end_offset > 0.0);
        ui.key(KeyInput::new(Key::Character("c".into()), KeyState::Pressed));
        assert_eq!(
            ui.focused().and_then(|id| semantic_label(&ui, id)),
            Some("Charlie".to_string())
        );
        let charlie_offset = ui
            .scroll_offset(scroll_id)
            .expect("the menu scroll exists")
            .y;
        assert!(charlie_offset < end_offset);
    }

    #[test]
    fn menus_refresh_live_and_switch_bar_with_keyboard_and_hover() {
        let source = r##"
            app_menu = "main"

            [data]
            title = "First"
            nested = "Nested"
            enabled = true
            checked = false
            fired = false

            [actions]
            fire = { set = { path = "fired", value = true } }

            [menus.main]
            items = [
              { label = "&File", items = [
                { label = "{title}", action = "fire", enabled = "{enabled}", checked = "{checked}" },
                { label = "Sub", items = [
                  { label = "{nested}", action = "fire", enabled = "{enabled}" },
                ] },
              ] },
              { label = "&Edit", items = [
                { label = "Reset", action = "fire" },
              ] },
            ]

            [ui]
            width = 320
            height = 200

            [[ui.children]]
            name = "area"
            pointer = true
            position = "absolute"
            left = 10
            top = 60
            width = 120
            height = 60
            context_menu = "main"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(320.0, 200.0));
        ui.set_client_menu_bar(true);
        assert!(ui.open_menu_bar());
        let first = menu_panel_item(&ui, "First");
        assert_eq!(first.checked, Some(false));
        assert_eq!(first.expanded, None);
        assert_eq!(first.has_popup, None);
        let sub = menu_panel_item(&ui, "Sub");
        assert!(sub.has_popup.is_some());
        assert_eq!(sub.expanded, Some(false));
        assert_eq!(sub.keyboard_shortcut, None);
        let file_bar = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == Role::MenuItem && node.label.as_deref() == Some("File"))
            .expect("the File bar entry exists");
        assert!(file_bar.has_popup.is_some());
        assert_eq!(file_bar.expanded, Some(true));
        assert_eq!(file_bar.access_key.as_deref(), Some("F"));
        let top_menu = menu_roles(&ui, Role::Menu);
        assert_eq!(top_menu.len(), 1);
        assert_eq!(top_menu[0].popup_for, Some(file_bar.id));
        ui.key(KeyInput::new(
            Key::Named(NamedKey::ArrowDown),
            KeyState::Pressed,
        ));
        assert_eq!(
            ui.focused(),
            Some(sub.id.node().expect("a menu node is a document node"))
        );
        ui.key(KeyInput::new(
            Key::Named(NamedKey::ArrowRight),
            KeyState::Pressed,
        ));
        assert_eq!(menu_roles(&ui, Role::Menu).len(), 2);
        assert_eq!(menu_panel_item(&ui, "Sub").expanded, Some(true));
        assert!(menu_panel_item(&ui, "Sub").has_popup.is_some());
        let nested_menu = menu_roles(&ui, Role::Menu);
        assert_eq!(nested_menu.len(), 2);
        assert_eq!(nested_menu[1].popup_for, Some(sub.id));
        assert_eq!(
            ui.focused().and_then(|id| semantic_label(&ui, id)),
            Some("Nested".to_string())
        );
        ui.store_mut()
            .set(&Path::parse("title"), Value::Text("Updated".to_string()));
        ui.store_mut()
            .set(&Path::parse("nested"), Value::Text("Deep".to_string()));
        ui.store_mut()
            .set(&Path::parse("checked"), Value::Bool(true));
        ui.update();
        assert!(ui.menu_open());
        assert_eq!(menu_roles(&ui, Role::Menu).len(), 2);
        let updated = menu_panel_item(&ui, "Updated");
        assert_eq!(updated.checked, Some(true));
        assert!(
            ui.semantics()
                .nodes
                .iter()
                .any(|node| node.label.as_deref() == Some("Deep"))
        );
        assert_eq!(
            ui.focused().and_then(|id| semantic_label(&ui, id)),
            Some("Deep".to_string())
        );
        ui.key(KeyInput::new(
            Key::Named(NamedKey::ArrowLeft),
            KeyState::Pressed,
        ));
        assert_eq!(menu_roles(&ui, Role::Menu).len(), 1);
        assert_eq!(
            ui.focused().and_then(|id| semantic_label(&ui, id)),
            Some("Sub".to_string())
        );
        ui.key(KeyInput::new(
            Key::Named(NamedKey::ArrowLeft),
            KeyState::Pressed,
        ));
        assert_eq!(
            menu_panel_item(&ui, "Reset").label.as_deref(),
            Some("Reset")
        );
        assert_eq!(
            ui.focused().and_then(|id| semantic_label(&ui, id)),
            Some("Reset".to_string())
        );
        let edit_bar = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == Role::MenuItem && node.label.as_deref() == Some("Edit"))
            .expect("the Edit bar entry exists");
        assert_eq!(edit_bar.expanded, Some(true));
        let edit_center = Point::new(
            edit_bar.bounds.origin.x + edit_bar.bounds.size.width / 2.0,
            edit_bar.bounds.origin.y + edit_bar.bounds.size.height / 2.0,
        );
        ui.key(KeyInput::new(
            Key::Named(NamedKey::ArrowLeft),
            KeyState::Pressed,
        ));
        assert_eq!(
            menu_panel_item(&ui, "Updated").label.as_deref(),
            Some("Updated")
        );
        ui.pointer_move(edit_center);
        assert_eq!(
            menu_panel_item(&ui, "Reset").label.as_deref(),
            Some("Reset")
        );
        assert_eq!(
            ui.semantics()
                .nodes
                .into_iter()
                .find(|node| node.role == Role::MenuItem && node.label.as_deref() == Some("Edit"))
                .and_then(|node| node.expanded),
            Some(true)
        );
    }

    #[test]
    fn menu_semantic_actions_expand_collapse_click_and_context_menu() {
        let source = r##"
            app_menu = "main"

            [data]
            fired = false
            can_fire = true

            [actions]
            fire = { set = { path = "fired", value = true } }

            [menus.main]
            items = [
              { label = "File", items = [
                { label = "&Run", action = "fire", enabled = "{can_fire}", shortcut = "Ctrl+R" },
                { label = "More", items = [
                  { label = "Nested", action = "fire", enabled = "{can_fire}" },
                ] },
              ] },
            ]

            [ui]
            width = 300
            height = 180

            [[ui.children]]
            name = "area"
            pointer = true
            position = "absolute"
            left = 10
            top = 60
            width = 120
            height = 60
            context_menu = "main"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(300.0, 180.0));
        ui.set_client_menu_bar(true);
        let file_bar = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == Role::MenuItem && node.label.as_deref() == Some("File"))
            .expect("the File bar entry exists");
        ui.semantic_action(file_bar.id, SemanticAction::Expand);
        assert!(ui.menu_open());
        let run = menu_panel_item(&ui, "Run");
        assert_eq!(run.access_key.as_deref(), Some("R"));
        assert_eq!(run.keyboard_shortcut.as_deref(), Some("ctrl+r"));
        let more = menu_panel_item(&ui, "More");
        assert!(more.has_popup.is_some());
        assert_eq!(more.expanded, Some(false));
        ui.semantic_action(more.id, SemanticAction::Expand);
        assert_eq!(menu_roles(&ui, Role::Menu).len(), 2);
        assert_eq!(menu_panel_item(&ui, "More").expanded, Some(true));
        ui.semantic_action(more.id, SemanticAction::Collapse);
        assert_eq!(menu_roles(&ui, Role::Menu).len(), 1);
        assert_eq!(menu_panel_item(&ui, "More").expanded, Some(false));
        let run = menu_panel_item(&ui, "Run");
        ui.semantic_action(run.id, SemanticAction::Click);
        assert!(!ui.menu_open());
        assert!(ui.store().expect(&Path::parse("fired")).as_bool());
        let area = ui.document().find("area").expect("area exists");
        ui.semantic_action(area, SemanticAction::ShowContextMenu);
        assert!(ui.menu_open());
        let menu = menu_roles(&ui, Role::Menu);
        assert_eq!(menu[0].popup_for, Some(area.into()));
        ui.close_menu();
        let file_bar = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == Role::MenuItem && node.label.as_deref() == Some("File"))
            .expect("the File bar entry exists");
        assert_eq!(file_bar.expanded, Some(false));
        ui.semantic_action(file_bar.id, SemanticAction::Collapse);
        assert!(!ui.menu_open());
    }

    #[test]
    fn drag_sources_resolve_payloads_and_content_drops_route_media() {
        let source = r##"
            [data]
            caption = "hello"
            files = ["a.txt", "b.txt"]
            dropped = false

            [actions]
            mark = { set = { path = "dropped", value = true } }

            [ui]
            width = 300
            height = 200

            [[ui.children]]
            name = "source"
            pointer = true
            position = "absolute"
            left = 10
            top = 10
            width = 80
            height = 40
            drag_source = { text = "{caption}", html = "<b>{caption}</b>", files = "{files}" }

            [[ui.children]]
            name = "target"
            position = "absolute"
            left = 100
            top = 10
            width = 120
            height = 80
            drop_target = true
            on_drop = "mark"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(300.0, 200.0));
        let (_, data) = ui
            .drag_source_at(Point::new(20.0, 20.0))
            .expect("the source node resolves drag data");
        let target_id = ui
            .document()
            .find("target")
            .expect("the drop target exists");
        assert_eq!(
            data.formats(),
            spes_transfer::TransferFormats::TEXT
                | spes_transfer::TransferFormats::HTML
                | spes_transfer::TransferFormats::FILES
        );
        assert_eq!(data.raw_text(), Some("hello"));
        assert_eq!(data.raw_html(), Some("<b>hello</b>".to_string()).as_deref());
        assert_eq!(
            data.files(),
            &[PathBuf::from("a.txt"), PathBuf::from("b.txt")]
        );
        assert!(ui.drag_source_at(Point::new(200.0, 150.0)).is_none());
        ui.take_events();
        let allowed = DropEffect::COPY | DropEffect::MOVE;
        let effect = ui.drag_hover(Point::new(120.0, 30.0), &data, allowed);
        assert_eq!(effect, DropEffect::COPY);
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::DragOver {
                target: Some(target),
                effect: DropEffect::COPY,
            } if *target == target_id
        )));
        let image =
            spes_transfer::TransferImage::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
        let dropped = spes_transfer::TransferData::from_parts(
            Some("caption".to_string()),
            Some("<b>rich</b>".to_string()),
            Some("**markdown**".to_string()),
            None,
            Vec::new(),
            Some(image),
        )
        .expect("the mixed drop payload exists");
        let effect = ui.drop_data(Point::new(120.0, 30.0), dropped.clone(), allowed);
        assert_eq!(effect, DropEffect::COPY);
        assert!(ui.store().expect(&Path::parse("dropped")).as_bool());
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::Drop {
                target: Some(target),
                data,
                effect: DropEffect::COPY,
            } if *target == target_id && *data == dropped
        )));
        assert_eq!(
            dropped.select_available(
                spes_transfer::TransferFormats::TEXT | spes_transfer::TransferFormats::HTML
            ),
            Some(spes_transfer::TransferFormat::Html)
        );
        assert_eq!(dropped.validate(), Ok(()));
    }

    #[test]
    fn rich_paste_applies_inline_styles_from_html_and_markdown() {
        let source = r##"
            [data]
            text = "Hi"

            [ui]
            width = 200
            height = 60

            [[ui.children]]
            name = "field"
            role = "text_input"
            position = "absolute"
            left = 0
            top = 0
            width = 200
            height = 60
            text = "{text}"
            pointer = true
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 60.0));
        let field = ui.document().find("field").expect("the field exists");
        ui.set_focus(Some(field));
        assert!(ui.select_all());
        let html = r##"<p><strong>Bold</strong> <span style="color:#ff0000">red</span></p>"##;
        let data = TransferData::from_html(html, None);
        assert_eq!(ui.paste_transfer(&data), Ok(true));
        let resolved = ui.resolved(field).unwrap();
        assert_eq!(resolved.text.as_deref(), Some("Bold red"));
        let bold = resolved
            .spans
            .iter()
            .find(|span| span.style.weight == Some(700))
            .expect("HTML paste preserves bold weight");
        assert_eq!(bold.text, "Bold");
        let red = resolved
            .spans
            .iter()
            .find(|span| span.text == "red")
            .expect("HTML paste preserves the colored run");
        assert!(red.style.color.is_some());
        assert!(ui.select_all());
        let markdown = TransferData::from_markdown("**Bold** *soft*", None);
        assert_eq!(ui.paste_transfer(&markdown), Ok(true));
        let resolved = ui.resolved(field).unwrap();
        assert_eq!(resolved.text.as_deref(), Some("Bold soft"));
        assert!(
            resolved
                .spans
                .iter()
                .any(|span| span.text == "Bold" && span.style.weight == Some(700))
        );
        assert!(resolved.spans.iter().any(|span| {
            span.text == "soft" && span.style.style == Some(spes_document::FontStyle::Italic)
        }));
        assert!(ui.select_all());
        let rich = TransferData::from_rich(&RichText::new(
            "Keep",
            vec![RichTextSpan::new(
                0,
                4,
                std::collections::BTreeMap::from([("font_weight".to_string(), Value::Int(700))]),
            )],
        ));
        assert_eq!(ui.paste_transfer(&rich), Ok(true));
        let resolved = ui.resolved(field).unwrap();
        assert_eq!(resolved.text.as_deref(), Some("Keep"));
        assert_eq!(resolved.spans[0].style.weight, Some(700));
    }

    #[test]
    fn structural_semantics_and_keyboard_actions_work_for_tabs_lists_trees_and_tables() {
        let source = r##"
            [data]
            tab_one = true
            tab_two = false
            sel_a = true
            sel_b = false
            sel_c = false
            tree_open = true
            tree_selected = false
            child_selected = true
            sort_col = "ascending"
            sorted_by = ""

            [actions]
            mark_sort = { set = { path = "sorted_by", value = "name" } }

            [ui]
            width = 500
            height = 520

            [[ui.children]]
            name = "tabs"
            role = "tab_list"
            position = "absolute"
            left = 0
            top = 0
            width = 300
            height = 40

            [[ui.children.children]]
            name = "tab1"
            role = "tab"
            label = "One"
            pointer = true
            focusable = true
            selected = "{tab_one}"
            width = 100
            height = 30

            [[ui.children.children]]
            name = "tab2"
            role = "tab"
            label = "Two"
            pointer = true
            focusable = true
            selected = "{tab_two}"
            width = 100
            height = 30

            [[ui.children]]
            name = "list"
            role = "list"
            multiselectable = true
            position = "absolute"
            left = 0
            top = 50
            width = 300
            height = 120

            [[ui.children.children]]
            name = "item_a"
            role = "list_item"
            label = "Alpha"
            pointer = true
            focusable = true
            selected = "{sel_a}"
            width = 100
            height = 30

            [[ui.children.children]]
            name = "item_b"
            role = "list_item"
            label = "Beta"
            focusable = true
            selected = "{sel_b}"
            width = 100
            height = 30

            [[ui.children.children]]
            name = "item_c"
            role = "list_item"
            label = "Gamma"
            pointer = true
            focusable = true
            selected = "{sel_c}"
            width = 100
            height = 30

            [[ui.children]]
            name = "tree"
            role = "tree"
            position = "absolute"
            left = 0
            top = 180
            width = 300
            height = 100

            [[ui.children.children]]
            name = "tree_root"
            role = "tree_item"
            label = "Root"
            expanded = "{tree_open}"
            focusable = true
            selected = "{tree_selected}"
            width = 200
            height = 30

            [[ui.children.children.children]]
            name = "tree_child"
            role = "tree_item"
            label = "Child"
            focusable = true
            selected = "{child_selected}"
            width = 180
            height = 30

            [[ui.children]]
            name = "table"
            role = "table"
            position = "absolute"
            left = 0
            top = 290
            width = 400
            height = 140

            [[ui.children.children]]
            name = "header_row"
            role = "row"
            width = 400
            height = 30

            [[ui.children.children.children]]
            name = "name_header"
            role = "column_header"
            label = "Name"
            focusable = true
            sort = "{sort_col}"
            on_click = "mark_sort"
            width = 200
            height = 30

            [[ui.children.children.children]]
            name = "score_header"
            role = "column_header"
            label = "Score"
            focusable = true
            width = 200
            height = 30

            [[ui.children.children]]
            name = "data_row"
            role = "row"
            width = 400
            height = 30

            [[ui.children.children.children]]
            name = "name_cell"
            role = "cell"
            label = "Alice"
            focusable = true
            width = 200
            height = 30

            [[ui.children.children.children]]
            name = "score_cell"
            role = "cell"
            label = "10"
            focusable = true
            width = 200
            height = 30
            "##;
        let mut ui = Ui::from_toml(source, Size::new(500.0, 520.0));
        let tab1 = ui.document().find("tab1").unwrap();
        let tab2 = ui.document().find("tab2").unwrap();
        let item_a = ui.document().find("item_a").unwrap();
        let item_b = ui.document().find("item_b").unwrap();
        let item_c = ui.document().find("item_c").unwrap();
        let tree_root = ui.document().find("tree_root").unwrap();
        let tree_child = ui.document().find("tree_child").unwrap();
        let name_header = ui.document().find("name_header").unwrap();
        let score_cell = ui.document().find("score_cell").unwrap();
        let semantics = ui.semantics();
        let node = |id| {
            semantics
                .nodes
                .iter()
                .find(|node| node.id == id)
                .expect("the semantic node exists")
                .clone()
        };
        assert_eq!(node(tab1).position_in_set, Some(0));
        assert_eq!(node(tab2).position_in_set, Some(1));
        assert_eq!(node(tab1).size_of_set, None);
        let tabs_id = node(tab1).parent.and_then(crate::SemanticId::node).unwrap();
        assert_eq!(node(tabs_id).size_of_set, Some(2));
        let list_id = node(item_a)
            .parent
            .and_then(crate::SemanticId::node)
            .unwrap();
        assert_eq!(node(list_id).size_of_set, Some(3));
        assert!(node(list_id).multiselectable);
        assert_eq!(node(item_b).position_in_set, Some(1));
        assert!(node(item_b).selectable);
        assert!(node(item_b).clickable);
        assert_eq!(node(tree_root).level, Some(0));
        assert_eq!(node(tree_root).size_of_set, Some(1));
        assert_eq!(node(tree_child).level, Some(1));
        assert_eq!(node(tree_child).position_in_set, Some(0));
        assert_eq!(node(tabs_id).row_count, None);
        let table_id = ui.document().find("table").expect("the table exists");
        assert_eq!(node(table_id).row_count, Some(2));
        assert_eq!(node(table_id).column_count, Some(2));
        assert_eq!(node(name_header).row_index, Some(0));
        assert_eq!(node(name_header).column_index, Some(0));
        assert_eq!(node(score_cell).row_index, Some(1));
        assert_eq!(node(score_cell).column_index, Some(1));
        assert_eq!(
            node(name_header).sort_direction,
            Some(spes_document::SortDirection::Ascending)
        );

        ui.set_focus(Some(tab1));
        let right = KeyInput::new(Key::Named(NamedKey::ArrowRight), KeyState::Pressed);
        assert_eq!(ui.key(right), Some(UiEvent::FocusChanged(Some(tab2))));
        assert_eq!(ui.focused(), Some(tab2));
        assert!(ui.store().expect(&Path::parse("tab_two")).as_bool());
        assert!(!ui.store().expect(&Path::parse("tab_one")).as_bool());

        ui.set_focus(Some(item_b));
        let ctrl_space = KeyInput::new(Key::Named(NamedKey::Space), KeyState::Pressed)
            .with_modifiers(Modifiers {
                control: true,
                ..Modifiers::default()
            });
        assert_eq!(
            ui.key(ctrl_space),
            Some(UiEvent::SelectionChanged {
                node: item_b,
                selected: true
            })
        );
        assert!(ui.store().expect(&Path::parse("sel_a")).as_bool());
        assert!(ui.store().expect(&Path::parse("sel_b")).as_bool());
        let right = KeyInput::new(Key::Named(NamedKey::ArrowRight), KeyState::Pressed);
        assert_eq!(ui.key(right), Some(UiEvent::FocusChanged(Some(item_c))));
        let ctrl_click = PointerEvent::mouse(PointerPhase::Started, Point::new(210.0, 65.0))
            .with_modifiers(Modifiers {
                control: true,
                ..Modifiers::default()
            });
        ui.pointer_event(ctrl_click);
        let ctrl_up = PointerEvent::mouse(PointerPhase::Ended, Point::new(210.0, 65.0))
            .with_modifiers(Modifiers {
                control: true,
                ..Modifiers::default()
            });
        ui.pointer_event(ctrl_up);
        assert!(ui.store().expect(&Path::parse("sel_c")).as_bool());
        assert!(ui.store().expect(&Path::parse("sel_b")).as_bool());
        let semantic = ui.semantic_action(item_b, SemanticAction::ToggleSelected);
        assert_eq!(
            semantic,
            Some(UiEvent::SelectionChanged {
                node: item_b,
                selected: false
            })
        );
        assert!(!ui.store().expect(&Path::parse("sel_b")).as_bool());

        ui.set_focus(Some(tree_root));
        let left = KeyInput::new(Key::Named(NamedKey::ArrowLeft), KeyState::Pressed);
        assert_eq!(
            ui.key(left),
            Some(UiEvent::ExpandChanged {
                node: tree_root,
                expanded: false
            })
        );
        assert!(
            !ui.semantics()
                .nodes
                .iter()
                .any(|node| node.id == tree_child)
        );
        assert!(!ui.store().expect(&Path::parse("tree_open")).as_bool());
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowRight),
                KeyState::Pressed
            )),
            Some(UiEvent::ExpandChanged {
                node: tree_root,
                expanded: true
            })
        );
        assert!(
            ui.semantics()
                .nodes
                .iter()
                .any(|node| node.id == tree_child)
        );
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowRight),
                KeyState::Pressed
            )),
            Some(UiEvent::FocusChanged(Some(tree_child)))
        );

        ui.set_focus(Some(name_header));
        ui.key(KeyInput::new(
            Key::Named(NamedKey::Enter),
            KeyState::Pressed,
        ));
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::Enter),
                KeyState::Released
            )),
            Some(UiEvent::SortRequested {
                node: name_header,
                direction: spes_document::SortDirection::Descending
            })
        );
        assert_eq!(
            ui.store().expect(&Path::parse("sorted_by")).as_text(),
            "name"
        );
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowRight),
                KeyState::Pressed
            )),
            Some(UiEvent::FocusChanged(Some(
                ui.document().find("score_header").unwrap()
            )))
        );
        ui.store_mut()
            .set(&Path::parse("sort_col"), Value::Text("descending".into()));
        ui.update();
        let semantic = ui.semantic_action(name_header, SemanticAction::Sort);
        assert_eq!(
            semantic,
            Some(UiEvent::SortRequested {
                node: name_header,
                direction: spes_document::SortDirection::Ascending
            })
        );
    }

    #[test]
    fn menu_refresh_preserves_scroll_and_pending_hover_delay() {
        let source = r##"
            [data]
            title = "Alpha"
            fired = false

            [actions]
            fire = { set = { path = "fired", value = true } }

            [menus.long]
            items = [
              { label = "{title}", action = "fire" },
              { label = "Bravo", action = "fire" },
              { label = "Charlie", action = "fire" },
              { label = "Delta", action = "fire" },
              { label = "Echo", action = "fire" },
              { label = "Foxtrot", action = "fire" },
              { label = "Golf", action = "fire" },
              { label = "Hotel", action = "fire" },
              { label = "India", action = "fire" },
              { label = "Juliet", action = "fire" },
              { label = "Kilo", action = "fire" },
              { label = "Lima", action = "fire" },
            ]

            [menus.nested]
            items = [
              { label = "Sub", items = [
                { label = "Deep", action = "fire" },
              ] },
            ]

            [ui]
            width = 300
            height = 180
            "##;
        let mut ui = Ui::from_toml(source, Size::new(300.0, 180.0));
        assert!(ui.open_menu("long", Point::new(40.0, 30.0)));
        let scroll_menu = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.scrollable && node.scroll_limit.height > 0.0)
            .expect("the long menu scrolls");
        let scroll_id = scroll_menu
            .id
            .node()
            .expect("a menu node is a document node");
        ui.key(KeyInput::new(Key::Named(NamedKey::End), KeyState::Pressed));
        let offset = ui.scroll_offset(scroll_id).expect("the menu scroll exists");
        assert!(offset.y > 0.0);
        ui.store_mut()
            .set(&Path::parse("title"), Value::Text("Updated".to_string()));
        ui.update();
        assert!(ui.menu_open());
        let refreshed = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.scrollable && node.scroll_limit.height > 0.0)
            .expect("the refreshed menu scrolls");
        assert_eq!(
            ui.scroll_offset(refreshed.id.node().expect("a menu node is a document node"))
                .expect("the refreshed scroll exists"),
            offset
        );
        assert_eq!(
            ui.focused().and_then(|id| semantic_label(&ui, id)),
            Some("Lima".to_string())
        );
        ui.close_menu();
        assert!(ui.open_menu("nested", Point::new(40.0, 30.0)));
        let sub = menu_panel_item(&ui, "Sub");
        let center = Point::new(
            sub.bounds.origin.x + sub.bounds.size.width / 2.0,
            sub.bounds.origin.y + sub.bounds.size.height / 2.0,
        );
        ui.pointer_move(center);
        assert!(ui.is_animating());
        ui.advance(0.06);
        assert_eq!(menu_roles(&ui, Role::Menu).len(), 1);
        ui.store_mut()
            .set(&Path::parse("title"), Value::Text("Final".to_string()));
        ui.update();
        assert!(ui.is_animating());
        ui.advance(0.07);
        assert_eq!(menu_roles(&ui, Role::Menu).len(), 2);
        assert_eq!(menu_panel_item(&ui, "Sub").expanded, Some(true));
    }

    #[test]
    fn scrollbar_dragging_track_paging_and_keyboard_scrolling() {
        let source = r##"
            [ui]
            width = 120
            height = 80
            direction = "column"

            [[ui.children]]
            name = "viewport"
            width = 100
            height = 60
            direction = "column"
            overflow = "scroll"
            pointer = true

            [[ui.children.children]]
            name = "first"
            width = 100
            height = 50
            flex_shrink = 0
            focusable = true

            [[ui.children.children]]
            name = "second"
            width = 100
            height = 50
            flex_shrink = 0

            [[ui.children.children]]
            name = "third"
            width = 100
            height = 50
            flex_shrink = 0

            [[ui.children.children]]
            name = "fourth"
            width = 100
            height = 50
            flex_shrink = 0
            "##;
        let mut ui = Ui::from_toml(source, Size::new(120.0, 80.0));
        let viewport = ui.document().find("viewport").unwrap();
        let first = ui.document().find("first").unwrap();
        let limit = ui.scroll_limit(viewport).unwrap();
        assert!(limit.height > 100.0);

        ui.set_focus(Some(first));
        let page_down = KeyInput::new(Key::Named(NamedKey::PageDown), KeyState::Pressed);
        assert!(ui.key(page_down.clone()).is_none());
        assert!((ui.scroll_offset(viewport).unwrap().y - 60.0).abs() < 1.0);
        ui.key(KeyInput::new(Key::Named(NamedKey::End), KeyState::Pressed));
        assert!((ui.scroll_offset(viewport).unwrap().y - limit.height).abs() < 1.0);
        ui.key(KeyInput::new(Key::Named(NamedKey::Home), KeyState::Pressed));
        assert_eq!(ui.scroll_offset(viewport).unwrap().y, 0.0);

        ui.scroll_to(viewport, Point::new(0.0, 40.0));
        let rect = *ui.rect(viewport).unwrap();
        let style = ui.resolved(viewport).unwrap().style.clone();
        let geometry = spes_paint::scrollbar_geometry(
            rect,
            &style,
            ui.scroll_offset(viewport).unwrap(),
            limit,
        );
        let axis = geometry
            .vertical
            .expect("the scrollbar has a vertical axis");
        let thumb_center = Point::new(
            axis.thumb.origin.x + axis.thumb.size.width * 0.5,
            axis.thumb.origin.y + axis.thumb.size.height * 0.5,
        );
        assert_eq!(ui.pointer_down(thumb_center), Some(viewport));
        let moved = Point::new(thumb_center.x, thumb_center.y + 12.0);
        let events = ui.pointer_event(PointerEvent::mouse(PointerPhase::Moved, moved));
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::Pointer {
                target: Some(target),
                ..
            } if *target == viewport
        )));
        let dragged = ui.scroll_offset(viewport).unwrap().y;
        assert!(dragged > 40.0, "dragging the thumb advances {dragged}");
        let released = ui.pointer_event(PointerEvent::mouse(PointerPhase::Ended, moved));
        assert!(
            !released
                .iter()
                .any(|event| matches!(event, UiEvent::Click(_))),
            "releasing a scrollbar drag does not click the content"
        );

        ui.scroll_to(viewport, Point::ZERO);
        let geometry = spes_paint::scrollbar_geometry(rect, &style, Point::ZERO, limit);
        let axis = geometry.vertical.unwrap();
        let page_point = Point::new(
            axis.thumb.origin.x + axis.thumb.size.width * 0.5,
            axis.track.origin.y + axis.track.size.height - 1.0,
        );
        assert_eq!(ui.pointer_down(page_point), Some(viewport));
        let paged = ui.scroll_offset(viewport).unwrap().y;
        assert!(paged > 0.0, "clicking the track pages the viewport");
        ui.pointer_up(page_point);
        assert_eq!(ui.cursor_at(thumb_center), CursorStyle::Default);
    }

    #[test]
    fn modal_scopes_pointer_focus_semantics_and_restores_focus() {
        let source = r##"
            [data]
            show = false

            [ui]
            width = 240
            height = 120

            [[ui.children]]
            name = "background"
            position = "absolute"
            left = 10
            top = 10
            width = 60
            height = 30
            pointer = true
            focusable = true

            [[ui.children]]
            name = "panel"
            visible = "{show}"
            modal = true
            position = "absolute"
            left = 120
            top = 10
            width = 100
            height = 90
            background = "#202020"
            pointer = true

            [[ui.children.children]]
            name = "first"
            width = 100
            height = 30
            focusable = true
            pointer = true

            [[ui.children.children]]
            name = "second"
            width = 100
            height = 30
            focusable = true
            pointer = true
            "##;
        let mut ui = Ui::from_toml(source, Size::new(240.0, 120.0));
        let background = ui.document().find("background").unwrap();
        let panel = ui.document().find("panel").unwrap();
        let first = ui.document().find("first").unwrap();
        let second = ui.document().find("second").unwrap();
        ui.set_focus(Some(background));
        assert_eq!(ui.focused(), Some(background));

        ui.store_mut().set(&Path::parse("show"), Value::Bool(true));
        ui.update();
        assert_eq!(ui.focused(), Some(first));
        assert_eq!(ui.hit_test(Point::new(20.0, 20.0)), None);
        assert_eq!(ui.pointer_down(Point::new(20.0, 20.0)), None);
        assert_eq!(ui.pointer_up(Point::new(20.0, 20.0)), None);
        let tab = KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed);
        assert_eq!(ui.key(tab), Some(UiEvent::FocusChanged(Some(second))));
        assert_eq!(
            ui.key(KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed)),
            Some(UiEvent::FocusChanged(Some(first)))
        );
        let semantics = ui.semantics();
        let modal = semantics
            .nodes
            .iter()
            .find(|node| node.id == panel)
            .expect("the modal dialog is exposed");
        assert!(modal.modal);
        assert!(
            !semantics.nodes.iter().any(|node| node.id == background),
            "background content is excluded from the modal semantics tree"
        );

        ui.store_mut().set(&Path::parse("show"), Value::Bool(false));
        ui.update();
        assert_eq!(ui.focused(), Some(background));
        assert_eq!(ui.hit_test(Point::new(20.0, 20.0)), Some(background));
        assert!(
            ui.semantics()
                .nodes
                .iter()
                .any(|node| node.id == background)
        );
    }

    #[test]
    fn tooltips_anchor_flip_shift_focus_and_dismiss() {
        let source = r##"
            [ui]
            name = "root"
            width = 200
            height = 120
            background = "#101010"

            [[ui.children]]
            name = "trigger"
            position = "absolute"
            left = 60
            top = 50
            width = 70
            height = 24
            pointer = true
            tooltip = "Helpful text"

            [[ui.children]]
            name = "top"
            position = "absolute"
            left = 20
            top = 0
            width = 80
            height = 20
            pointer = true
            tooltip = "Near the top edge"

            [[ui.children]]
            name = "right"
            position = "absolute"
            left = 180
            top = 60
            width = 20
            height = 20
            pointer = true
            tooltip = "Near the right edge"

            [[ui.children]]
            name = "focused"
            position = "absolute"
            left = 20
            top = 84
            width = 70
            height = 20
            pointer = true
            focusable = true
            tooltip = "Focus tip"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 120.0));
        let trigger = ui.document().find("trigger").unwrap();
        let top = ui.document().find("top").unwrap();
        let right = ui.document().find("right").unwrap();
        let focused = ui.document().find("focused").unwrap();

        assert_eq!(ui.pointer_move(Point::new(80.0, 60.0)), Some(trigger));
        assert!(ui.tooltip_node().is_none());
        assert!(ui.is_animating());
        ui.advance(0.2);
        assert!(ui.tooltip_node().is_none());
        ui.advance(0.4);
        let node = ui
            .tooltip_node()
            .expect("the tooltip appears after the delay");
        assert_eq!(ui.tooltip_anchor(), Some(trigger));
        assert_eq!(ui.tooltip_text(), Some("Helpful text"));
        let rect = *ui.rect(node).unwrap();
        let anchor = *ui.rect(trigger).unwrap();
        assert!(
            rect.bottom() <= anchor.origin.y,
            "tooltip sits above the anchor: {rect:?} {anchor:?}"
        );
        assert!(
            rect.origin.x >= 0.0 && rect.right() <= 200.0 && rect.origin.y >= 0.0,
            "tooltip stays inside the viewport: {rect:?}"
        );
        let semantics = ui.semantics();
        assert!(semantics.nodes.iter().any(|semantic| {
            semantic.role == Role::Tooltip && semantic.label.as_deref() == Some("Helpful text")
        }));
        let trigger_semantics = semantics
            .nodes
            .iter()
            .find(|semantic| semantic.id == trigger)
            .expect("the trigger is semantic");
        assert_eq!(trigger_semantics.tooltip.as_deref(), Some("Helpful text"));
        assert!(!ui.is_animating());

        ui.pointer_move(Point::new(30.0, 10.0));
        assert_eq!(ui.hovered(), Some(top));
        assert!(ui.tooltip_node().is_none());
        ui.advance(0.6);
        let node = ui.tooltip_node().expect("the edge tooltip appears");
        let rect = *ui.rect(node).unwrap();
        let anchor = *ui.rect(top).unwrap();
        assert!(
            rect.origin.y >= anchor.bottom(),
            "tooltip flips below near the top edge: {rect:?} {anchor:?}"
        );
        assert!(rect.origin.x >= 4.0 && rect.right() <= 196.0);

        ui.pointer_move(Point::new(190.0, 70.0));
        assert_eq!(ui.hovered(), Some(right));
        ui.advance(0.6);
        let node = ui.tooltip_node().expect("the right edge tooltip appears");
        let rect = *ui.rect(node).unwrap();
        assert!(
            rect.right() <= 196.0 && rect.origin.x >= 4.0,
            "tooltip shifts inside the right edge: {rect:?}"
        );

        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::Escape),
                KeyState::Pressed
            )),
            None
        );
        assert!(ui.tooltip_node().is_none());
        assert!(!ui.is_animating());
        ui.pointer_move(Point::new(100.0, 110.0));
        ui.pointer_move(Point::new(190.0, 70.0));
        ui.advance(0.6);
        assert!(ui.tooltip_node().is_some());

        ui.pointer_leave();
        assert!(ui.tooltip_node().is_none());
        ui.set_focus(Some(focused));
        ui.advance(0.6);
        assert_eq!(ui.tooltip_anchor(), Some(focused));
        assert!(ui.tooltip_node().is_some());
        ui.set_focus(None);
        assert!(ui.tooltip_node().is_none());
    }

    #[test]
    fn typography_truncation_and_filters_parse_and_apply() {
        let source = r##"
            [ui]
            width = 180
            height = 160
            background = "#000000"

            [[ui.children]]
            name = "clamped"
            position = "absolute"
            left = 8
            top = 8
            width = 100
            text = "one two three four five six seven eight nine"
            font_size = 16
            wrap = "word"
            max_lines = 2
            text_overflow = "ellipsis"
            letter_spacing = 0.5
            word_spacing = 1.0
            text_align = "justify"
            color = "#ffffff"

            [[ui.children]]
            name = "unbounded"
            position = "absolute"
            left = 8
            top = 80
            width = 100
            text = "one two three four five six seven eight nine"
            font_size = 16
            wrap = "word"
            color = "#ffffff"

            [[ui.children]]
            name = "filtered"
            position = "absolute"
            left = 130
            top = 8
            width = 30
            height = 30
            background = "#ffffff"
            filter = "brightness(50%)"
            backdrop_filter = "grayscale(1)"
            "##;
        let ui = Ui::from_toml(source, Size::new(180.0, 160.0));
        let clamped = ui.document().find("clamped").unwrap();
        let unbounded = ui.document().find("unbounded").unwrap();
        let clamped_rect = *ui.rect(clamped).unwrap();
        let unbounded_rect = *ui.rect(unbounded).unwrap();
        assert!(clamped_rect.size.height < unbounded_rect.size.height);
        assert_eq!(ui.resolved(clamped).unwrap().style.text.max_lines, Some(2));
        assert_eq!(ui.resolved(clamped).unwrap().style.text.letter_spacing, 0.5);
        assert_eq!(ui.resolved(clamped).unwrap().style.text.word_spacing, 1.0);
        let filtered = ui.document().find("filtered").unwrap();
        let style = &ui.resolved(filtered).unwrap().style;
        assert!(!style.filter.is_identity());
        assert!(!style.backdrop_filter.is_identity());
    }

    #[test]
    fn range_controls_step_through_keyboard_actions_and_pointer() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            volume = 40.0
            count = 5
            progress = 25.0
            changes = 0

            [actions.bump]
            add = { path = "changes", by = 1 }

            [ui]
            width = 300
            height = 240

            [[ui.children]]
            name = "volume"
            role = "slider"
            value = "{volume}"
            min = 0
            max = 100
            step = 5
            jump = 20
            position = "absolute"
            left = 10
            top = 10
            width = 100
            height = 20
            pointer = true
            focusable = true
            on_change = "bump"

            [[ui.children]]
            name = "count"
            role = "spin_button"
            value = "{count}"
            min = 0
            max = 10
            step = 1
            jump = 5
            position = "absolute"
            left = 10
            top = 40
            width = 100
            height = 20
            focusable = true

            [[ui.children]]
            name = "progress"
            role = "progress"
            value = "{progress}"
            min = 0
            max = 100
            step = 1
            position = "absolute"
            left = 10
            top = 70
            width = 100
            height = 10

            [[ui.children]]
            name = "meter"
            role = "meter"
            value = "{progress}"
            position = "absolute"
            left = 10
            top = 90
            width = 100
            height = 10

            [[ui.children]]
            name = "choice"
            role = "combo_box"
            value = "{volume}"
            min = 0
            max = 100
            step = 10
            position = "absolute"
            left = 10
            top = 120
            width = 100
            height = 20
            focusable = true
            "##,
            Size::new(300.0, 240.0),
        );
        let volume = ui.document().find("volume").unwrap();
        let count = ui.document().find("count").unwrap();
        let progress = ui.document().find("progress").unwrap();
        let meter = ui.document().find("meter").unwrap();
        let choice = ui.document().find("choice").unwrap();
        assert_eq!(ui.numeric_value(volume).unwrap().value, 40.0);
        assert_eq!(ui.numeric_value(count).unwrap().value, 5.0);
        assert_eq!(ui.numeric_value(progress).unwrap().max, 100.0);
        assert_eq!(ui.numeric_value(meter).unwrap().step, 0.01);

        ui.set_focus(Some(volume));
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowRight),
                KeyState::Pressed
            )),
            Some(UiEvent::ValueChanged {
                node: volume,
                value: 45.0
            })
        );
        assert_eq!(ui.store().expect(&Path::parse("volume")).as_float(), 45.0);
        assert_eq!(ui.store().expect(&Path::parse("changes")).as_int(), 1);
        assert!(
            ui.take_events()
                .iter()
                .any(|event| matches!(event, UiEvent::Action { name, target: Some(target) } if name == "bump" && *target == volume))
        );
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::PageUp),
                KeyState::Pressed
            )),
            Some(UiEvent::ValueChanged {
                node: volume,
                value: 65.0
            })
        );
        assert_eq!(
            ui.key(KeyInput::new(Key::Named(NamedKey::End), KeyState::Pressed)),
            Some(UiEvent::ValueChanged {
                node: volume,
                value: 100.0
            })
        );
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowLeft),
                KeyState::Pressed
            )),
            Some(UiEvent::ValueChanged {
                node: volume,
                value: 95.0
            })
        );
        assert_eq!(
            ui.key(KeyInput::new(Key::Named(NamedKey::Home), KeyState::Pressed)),
            Some(UiEvent::ValueChanged {
                node: volume,
                value: 0.0
            })
        );
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowLeft),
                KeyState::Pressed
            )),
            None
        );
        assert_eq!(ui.store().expect(&Path::parse("volume")).as_float(), 0.0);
        ui.take_events();

        let rect = *ui.rect(volume).unwrap();
        let quarter = Point::new(
            rect.origin.x + rect.size.width * 0.25,
            rect.origin.y + rect.size.height * 0.5,
        );
        let half = Point::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height * 0.5,
        );
        assert_eq!(ui.pointer_down(quarter), Some(volume));
        assert_eq!(ui.store().expect(&Path::parse("volume")).as_float(), 25.0);
        let moved = ui.pointer_event(PointerEvent::mouse(PointerPhase::Moved, half));
        assert!(moved.iter().any(|event| matches!(event, UiEvent::ValueChanged { node, value } if *node == volume && *value == 50.0)));
        assert_eq!(ui.store().expect(&Path::parse("volume")).as_float(), 50.0);
        ui.pointer_up(half);
        assert_eq!(ui.store().expect(&Path::parse("volume")).as_float(), 50.0);

        ui.set_focus(Some(count));
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowRight),
                KeyState::Pressed
            )),
            Some(UiEvent::ValueChanged {
                node: count,
                value: 6.0
            })
        );
        assert_eq!(ui.store().expect(&Path::parse("count")).as_int(), 6);
        assert_eq!(
            ui.semantic_action(count, SemanticAction::Decrement),
            Some(UiEvent::ValueChanged {
                node: count,
                value: 5.0
            })
        );
        assert_eq!(
            ui.semantic_action(count, SemanticAction::SetNumericValue(99.0)),
            Some(UiEvent::ValueChanged {
                node: count,
                value: 10.0
            })
        );
        assert_eq!(ui.semantic_action(count, SemanticAction::Increment), None);

        assert_eq!(
            ui.semantic_action(progress, SemanticAction::Increment),
            None
        );
        assert_eq!(
            ui.semantic_action(progress, SemanticAction::SetNumericValue(1.0)),
            None
        );
        ui.set_focus(Some(choice));
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowRight),
                KeyState::Pressed
            )),
            Some(UiEvent::ValueChanged {
                node: choice,
                value: 60.0
            })
        );

        ui.store_mut()
            .set(&Path::parse("volume"), Value::Float(80.0));
        ui.update();
        assert_eq!(ui.numeric_value(volume).unwrap().value, 80.0);
        ui.set_focus(Some(volume));
        assert_eq!(
            ui.key(KeyInput::new(Key::Character("x".into()), KeyState::Pressed)),
            Some(UiEvent::UnhandledKey(KeyInput::new(
                Key::Character("x".into()),
                KeyState::Pressed
            )))
        );
    }

    #[test]
    fn layout_box_tween_animates_hits_semantics_and_scroll_range() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            x = 10
            w = 50
            height = 40

            [ui]
            width = 200
            height = 100
            direction = "column"

            [[ui.children]]
            name = "card"
            transition = { delay_ms = 50, duration_ms = 100, easing = "linear" }
            position = "absolute"
            left = "{x}"
            top = 10
            width = "{w}"
            height = 20
            pointer = true

            [[ui.children]]
            name = "scroll"
            position = "absolute"
            left = 0
            top = 40
            width = 200
            height = 60
            direction = "column"
            overflow = "scroll"
            pointer = true

            [[ui.children.children]]
            name = "content"
            transition = { delay_ms = 50, duration_ms = 100, easing = "linear" }
            width = 200
            height = "{height}"
            flex_shrink = 0
            "##,
            Size::new(200.0, 100.0),
        );
        let card = ui.document().find("card").unwrap();
        let scroll = ui.document().find("scroll").unwrap();
        let content = ui.document().find("content").unwrap();
        assert_eq!(
            ui.rect(card).copied(),
            Some(Rect::new(10.0, 10.0, 50.0, 20.0))
        );
        let initial_limit = ui.scroll_limit(scroll).unwrap();
        ui.store_mut().set(&Path::parse("x"), Value::Int(90));
        ui.store_mut().set(&Path::parse("w"), Value::Int(100));
        ui.store_mut().set(&Path::parse("height"), Value::Int(200));
        ui.update();
        assert!(ui.is_animating());
        assert_eq!(
            ui.rect(card).copied(),
            Some(Rect::new(10.0, 10.0, 50.0, 20.0))
        );
        assert_eq!(ui.rect(content).unwrap().size.height, 40.0);
        let target_limit = ui.scroll_limit(scroll).unwrap();
        assert!(target_limit.height > initial_limit.height);
        assert_eq!(ui.hit_test(Point::new(110.0, 20.0)), None);
        let semantics = ui.semantics();
        let card_semantics = semantics.nodes.iter().find(|node| node.id == card).unwrap();
        assert_eq!(card_semantics.bounds, *ui.bounds(card).unwrap());

        ui.advance(0.04);
        assert_eq!(
            ui.rect(card).copied(),
            Some(Rect::new(10.0, 10.0, 50.0, 20.0))
        );
        assert_eq!(ui.rect(content).unwrap().size.height, 40.0);
        ui.advance(0.01);
        assert_eq!(
            ui.rect(card).copied(),
            Some(Rect::new(10.0, 10.0, 50.0, 20.0))
        );
        assert_eq!(ui.rect(content).unwrap().size.height, 40.0);
        ui.advance(0.05);
        let mid_card = *ui.rect(card).unwrap();
        assert!((mid_card.origin.x - 50.0).abs() < 0.01);
        assert!((mid_card.size.width - 75.0).abs() < 0.01);
        assert_eq!(ui.hit_test(Point::new(60.0, 20.0)), Some(card));
        assert_eq!(ui.hit_test(Point::new(20.0, 20.0)), None);
        assert!((ui.rect(content).unwrap().size.height - 120.0).abs() < 0.01);
        assert_eq!(ui.scroll_limit(scroll).unwrap(), target_limit);
        let semantics = ui.semantics();
        let card_semantics = semantics.nodes.iter().find(|node| node.id == card).unwrap();
        assert_eq!(card_semantics.bounds, *ui.bounds(card).unwrap());
        assert_eq!(card_semantics.bounds, mid_card);

        assert!(!ui.advance(0.05));
        assert_eq!(
            ui.rect(card).copied(),
            Some(Rect::new(90.0, 10.0, 100.0, 20.0))
        );
        assert_eq!(ui.rect(content).unwrap().size.height, 200.0);
        assert_eq!(ui.scroll_limit(scroll).unwrap(), target_limit);
        assert_eq!(ui.hit_test(Point::new(110.0, 20.0)), Some(card));
        assert!(!ui.is_animating());

        ui.set_reduce_motion(true);
        ui.store_mut().set(&Path::parse("w"), Value::Int(30));
        ui.update();
        assert_eq!(ui.rect(card).unwrap().size.width, 30.0);
        assert!(!ui.is_animating());
    }

    #[test]
    fn layout_box_spring_interpolates_and_settles() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            w = 40

            [ui]
            width = 200
            height = 80

            [[ui.children]]
            name = "box"
            transition = { delay_ms = 50, stiffness = 400, damping = 20, mass = 1 }
            width = "{w}"
            height = 20
            pointer = true
            "##,
            Size::new(200.0, 80.0),
        );
        let node = ui.document().find("box").unwrap();
        ui.store_mut().set(&Path::parse("w"), Value::Int(100));
        ui.update();
        assert_eq!(ui.rect(node).unwrap().size.width, 40.0);
        ui.advance(1.0 / 60.0);
        assert_eq!(ui.rect(node).unwrap().size.width, 40.0);
        let mut saw_intermediate = false;
        for _ in 0..240 {
            if !ui.advance(1.0 / 60.0) {
                break;
            }
            let width = ui.rect(node).unwrap().size.width;
            if width > 40.5 && width < 99.5 {
                saw_intermediate = true;
            }
            let semantics = ui.semantics();
            let bounds = semantics
                .nodes
                .iter()
                .find(|semantic| semantic.id == node)
                .unwrap()
                .bounds;
            assert_eq!(bounds, *ui.bounds(node).unwrap());
        }
        assert!(saw_intermediate);
        assert_eq!(ui.rect(node).unwrap().size.width, 100.0);
        assert!(!ui.is_animating());
    }

    #[test]
    fn z_index_controls_paint_hit_semantics_and_stacking_contexts() {
        let mut ui = Ui::from_toml(
            r##"
            [ui]
            width = 200
            height = 100

            [[ui.children]]
            name = "low"
            position = "absolute"
            left = 10
            top = 10
            width = 80
            height = 40
            pointer = true
            background = "#ff0000"

            [[ui.children]]
            name = "high"
            position = "absolute"
            left = 10
            top = 10
            width = 80
            height = 40
            pointer = true
            background = "#00ff00"
            z_index = 5

            [[ui.children]]
            name = "context"
            position = "absolute"
            left = 0
            top = 0
            width = 100
            height = 100
            opacity = 0.5

            [[ui.children.children]]
            name = "nested"
            position = "absolute"
            left = 10
            top = 10
            width = 80
            height = 40
            pointer = true
            background = "#0000ff"
            z_index = 100
            "##,
            Size::new(200.0, 100.0),
        );
        let high = ui.document().find("high").unwrap();
        let context = ui.document().find("context").unwrap();
        let low = ui.document().find("low").unwrap();
        assert_eq!(ui.hit_test(Point::new(20.0, 20.0)), Some(high));
        let semantics = ui.semantics();
        let root_children = semantics
            .nodes
            .iter()
            .find(|node| node.id == ui.document().root())
            .unwrap()
            .children
            .clone();
        let order: Vec<NodeId> = root_children
            .iter()
            .map(|id| id.node().expect("document node"))
            .collect();
        assert_eq!(order, vec![low, context, high]);
    }

    #[test]
    fn fixed_nodes_stay_hit_testable_outside_clipped_scrolled_ancestors() {
        let mut ui = Ui::from_toml(
            r##"
            [ui]
            width = 200
            height = 100

            [[ui.children]]
            name = "viewport"
            width = 200
            height = 100
            overflow = "scroll"
            direction = "column"

            [[ui.children.children]]
            name = "content"
            width = "100%"
            height = 300
            flex_shrink = 0
            direction = "column"

            [[ui.children.children.children]]
            name = "clip"
            width = 100
            height = 80
            overflow = "hidden"

            [[ui.children.children.children.children]]
            name = "fixed"
            position = "fixed"
            left = 150
            top = 10
            width = 40
            height = 20
            pointer = true
            "##,
            Size::new(200.0, 100.0),
        );
        let viewport = ui.document().find("viewport").unwrap();
        let fixed = ui.document().find("fixed").unwrap();
        assert!(ui.scroll_to(viewport, Point::new(0.0, 40.0)));
        assert_eq!(ui.hit_test(Point::new(160.0, 15.0)), Some(fixed));
        let bounds = *ui.bounds(fixed).unwrap();
        assert_eq!(bounds, Rect::new(150.0, 10.0, 40.0, 20.0));
        let semantics = ui.semantics();
        let fixed_semantics = semantics
            .nodes
            .iter()
            .find(|node| node.id == fixed)
            .unwrap();
        assert_eq!(fixed_semantics.bounds, bounds);
    }

    #[test]
    fn declarative_list_actions_push_insert_remove_and_clear() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            items = [
                { title = "Alpha" },
                { title = "Beta" },
            ]

            [data.next]
            title = "Inserted"

            [actions.append]
            push = { path = "items", value = { title = "Appended" } }

            [actions.insert]
            insert = { path = "items", index = 1, value = "{next}" }

            [actions.remove]
            remove = { path = "items", index = 0 }

            [actions.clear]
            clear = { path = "items" }

            [ui]
            width = 200
            height = 100

            [[ui.children]]
            name = "list"
            direction = "column"
            width = 200
            height = 100
            overflow = "scroll"
            for_each = "items"
            item_extent = 20

            [[ui.children.children]]
            height = 20
            width = "100%"

            [[ui.children.children.children]]
            text = "{item.title}"
            "##,
            Size::new(200.0, 100.0),
        );
        let list = ui.document().find("list").unwrap();
        let titles = |ui: &Ui| -> Vec<String> {
            let content = ui.document().list_content(list).unwrap();
            ui.document()
                .node(content)
                .children()
                .iter()
                .map(|root| {
                    ui.document()
                        .subtree(*root)
                        .into_iter()
                        .filter_map(|id| ui.resolved(id).and_then(|node| node.text.clone()))
                        .collect::<Vec<_>>()
                        .join("|")
                })
                .collect()
        };
        assert_eq!(titles(&ui), vec!["Alpha", "Beta"]);
        assert!(ui.invoke_action("append", None));
        assert_eq!(titles(&ui), vec!["Alpha", "Beta", "Appended"]);
        assert!(ui.invoke_action("insert", None));
        assert_eq!(titles(&ui), vec!["Alpha", "Inserted", "Beta", "Appended"]);
        assert!(ui.invoke_action("remove", None));
        assert_eq!(titles(&ui), vec!["Inserted", "Beta", "Appended"]);
        assert!(ui.invoke_action("clear", None));
        assert!(titles(&ui).is_empty());
        assert!(
            ui.store()
                .expect(&Path::parse("items"))
                .as_list()
                .is_empty()
        );
    }

    #[test]
    fn action_history_groups_interactions_and_keyboard_shortcuts_rewind() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            count = 0
            flag = false

            [actions.increment]
            add = { path = "count", by = 1 }

            [ui]
            width = 200
            height = 100
            direction = "column"

            [[ui.children]]
            name = "button"
            pointer = true
            on_click = "increment"
            width = 100
            height = 20

            [[ui.children]]
            name = "check"
            role = "checkbox"
            checked = "{flag}"
            on_change = "increment"
            pointer = true
            width = 100
            height = 20
            "##,
            Size::new(200.0, 100.0),
        );
        let button = ui.document().find("button").unwrap();
        let check = ui.document().find("check").unwrap();
        let count = |ui: &Ui| ui.store().expect(&Path::parse("count")).as_int();
        let flag = |ui: &Ui| ui.store().expect(&Path::parse("flag")).as_bool();
        assert!(!ui.can_undo());
        assert!(ui.invoke_action("increment", Some(button)));
        assert!(ui.invoke_action("increment", Some(button)));
        assert_eq!(count(&ui), 2);
        assert!(ui.can_undo());
        assert!(ui.undo());
        assert_eq!(count(&ui), 1);
        assert!(ui.can_redo());
        let undo_key = KeyInput::new(Key::Character("z".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        let redo_key = KeyInput::new(Key::Character("y".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        assert_eq!(ui.key(undo_key.clone()), None);
        assert_eq!(count(&ui), 0);
        assert_eq!(ui.key(redo_key), None);
        assert_eq!(count(&ui), 1);
        assert_eq!(
            ui.key(
                KeyInput::new(Key::Character("z".into()), KeyState::Pressed).with_modifiers(
                    Modifiers {
                        control: true,
                        shift: true,
                        ..Modifiers::default()
                    }
                )
            ),
            None
        );
        assert_eq!(count(&ui), 2);
        let check_rect = *ui.rect(check).unwrap();
        let center = Point::new(
            check_rect.origin.x + check_rect.size.width * 0.5,
            check_rect.origin.y + check_rect.size.height * 0.5,
        );
        ui.pointer_down(center);
        assert_eq!(ui.pointer_up(center), Some(UiEvent::Click(check)));
        assert!(flag(&ui));
        assert_eq!(count(&ui), 3);
        assert!(ui.undo());
        assert!(!flag(&ui));
        assert_eq!(count(&ui), 2);
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::Undo { label } if label == "Toggle"
        )));
        assert!(ui.redo());
        assert!(flag(&ui));
        assert_eq!(count(&ui), 3);
    }

    #[test]
    fn slider_drag_records_one_history_step() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            level = 0.0

            [ui]
            width = 120
            height = 30

            [[ui.children]]
            name = "slider"
            role = "slider"
            value = "{level}"
            min = 0
            max = 100
            step = 1
            pointer = true
            width = 100
            height = 20
            "##,
            Size::new(120.0, 30.0),
        );
        let start = Point::new(50.0, 10.0);
        let end = Point::new(80.0, 10.0);
        ui.pointer_event(PointerEvent::mouse(PointerPhase::Started, start));
        ui.pointer_event(PointerEvent::mouse(
            PointerPhase::Moved,
            Point::new(65.0, 10.0),
        ));
        ui.pointer_event(PointerEvent::mouse(PointerPhase::Moved, end));
        ui.pointer_event(PointerEvent::mouse(PointerPhase::Ended, end));
        let level = |ui: &Ui| ui.store().expect(&Path::parse("level")).as_float();
        assert!((level(&ui) - 80.0).abs() < 1.0);
        assert!(ui.can_undo());
        assert!(ui.undo());
        assert_eq!(level(&ui), 0.0);
        assert!(!ui.can_undo());
        assert!(ui.redo());
        assert!((level(&ui) - 80.0).abs() < 1.0);
    }

    #[test]
    fn unified_history_coalesces_text_sessions_and_runs_command_actions() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            note = "ab"
            count = 0

            [actions.bump]
            add = { path = "count", by = 1 }

            [menus.edit]
            items = [
                { label = "Undo", action = "undo", enabled = true },
                { label = "Redo", action = "redo", enabled = true },
            ]

            [ui]
            width = 240
            height = 100

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{note}"
            width = 180
            height = 30
            pointer = true
            focusable = true
            "##,
            Size::new(240.0, 100.0),
        );
        let field = ui.document().find("field").expect("the field exists");
        ui.set_focus(Some(field));
        let note = |ui: &Ui| {
            ui.store()
                .expect(&Path::parse("note"))
                .as_text()
                .to_string()
        };
        let count = |ui: &Ui| ui.store().expect(&Path::parse("count")).as_int();
        for character in ["c", "d"] {
            ui.key(KeyInput::new(
                Key::Character(character.into()),
                KeyState::Pressed,
            ));
        }
        assert_eq!(note(&ui), "abcd");
        assert_eq!(ui.undo_label(), Some("Edit text"));
        assert!(ui.invoke_action("bump", Some(field)));
        assert_eq!(count(&ui), 1);
        let menu = ui.menu_state("edit").expect("the edit menu resolves");
        let spes_document::ResolvedMenuEntry::Item(undo_item) = &menu.items[0] else {
            panic!("the first edit entry is an item");
        };
        assert_eq!(undo_item.action, "undo");
        assert!(ui.invoke_action("undo", None));
        assert_eq!(count(&ui), 0);
        assert_eq!(note(&ui), "abcd");
        assert!(ui.invoke_action("redo", None));
        assert_eq!(count(&ui), 1);
        assert!(ui.undo());
        assert_eq!(count(&ui), 0);
        assert!(ui.undo());
        assert_eq!(note(&ui), "ab");
        assert!(ui.redo());
        assert_eq!(note(&ui), "abcd");
        assert!(ui.redo());
        assert_eq!(count(&ui), 1);
    }

    #[test]
    fn keyed_lists_preserve_item_identity_and_scroll_by_index() {
        let items: Vec<String> = (0..500)
            .map(|index| format!("{{ id = {index}, title = \"Item {index}\" }}"))
            .collect();
        let source = format!(
            r##"
            [data]
            items = [{}]

            [ui]
            width = 200
            height = 100

            [[ui.children]]
            name = "list"
            direction = "column"
            width = 200
            height = 100
            overflow = "scroll"
            for_each = "items"
            item_extent = 20
            item_key = "id"

            [[ui.children.children]]
            pointer = true
            width = "100%"
            height = 20

            [[ui.children.children.children]]
            text = "{{item.title}} #{{index}}"
            "##,
            items.join(", ")
        );
        let mut ui = Ui::from_toml(&source, Size::new(200.0, 100.0));
        let list = ui.document().find("list").unwrap();
        let content = ui.document().list_content(list).unwrap();
        let text_of = |ui: &Ui, root: NodeId| {
            ui.document()
                .subtree(root)
                .into_iter()
                .find_map(|id| ui.resolved(id).and_then(|resolved| resolved.text.clone()))
                .unwrap()
        };
        let initial = ui.document().node(content).children().to_vec();
        assert_eq!(initial.len(), 5);
        assert_eq!(text_of(&ui, initial[2]), "Item 2 #2");
        let mut list_values = ui.store().expect(&Path::parse("items")).as_list().to_vec();
        let moved = list_values.remove(2);
        list_values.insert(1, moved);
        ui.store_mut()
            .set(&Path::parse("items"), Value::List(list_values));
        ui.update();
        let reordered = ui.document().node(content).children().to_vec();
        assert_eq!(reordered[0], initial[0]);
        assert_eq!(reordered[1], initial[2]);
        assert_eq!(reordered[2], initial[1]);
        assert_eq!(text_of(&ui, reordered[1]), "Item 2 #1");
        assert_eq!(text_of(&ui, reordered[2]), "Item 1 #2");
        assert_eq!(ui.document().preorder().len(), 13);
        assert!(ui.scroll_to_item(list, 300));
        assert_eq!(ui.scroll_offset(list).unwrap().y, 6000.0);
        let slots = ui.document().node(content).children().to_vec();
        assert_eq!(slots.len(), 5);
        assert_eq!(text_of(&ui, slots[0]), "Item 300 #300");
        assert_eq!(text_of(&ui, slots[4]), "Item 304 #304");
        assert!(!ui.ensure_item_visible(list, 303));
        assert!(ui.ensure_item_visible(list, 498));
        assert_eq!(ui.scroll_offset(list).unwrap().y, 9880.0);
        let slots = ui.document().node(content).children().to_vec();
        assert_eq!(text_of(&ui, *slots.last().unwrap()), "Item 498 #498");
        assert!(ui.scroll_to_item(list, 499));
        assert_eq!(ui.scroll_offset(list).unwrap().y, 9900.0);
        let slots = ui.document().node(content).children().to_vec();
        assert_eq!(text_of(&ui, *slots.last().unwrap()), "Item 499 #499");
    }

    #[test]
    fn keyed_list_drag_reorder_preserves_nodes_updates_indicator_and_undoes() {
        let source = r##"
            [data]
            items = [
                { id = "a", label = "Alpha" },
                { id = "b", label = "Beta" },
                { id = "c", label = "Gamma" },
            ]
            reorders = 0

            [actions.reordered]
            add = { path = "reorders", by = 1 }

            [ui]
            width = 200
            height = 120

            [[ui.children]]
            name = "list"
            width = 200
            height = 120
            direction = "column"
            overflow = "scroll"
            for_each = "items"
            item_extent = 30
            item_key = "id"
            reorderable = true
            on_reorder = "reordered"

            [[ui.children.children]]
            width = "100%"
            height = 30
            pointer = true
            focusable = true

            [[ui.children.children.children]]
            text = "{item.label}"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 120.0));
        let list = ui.document().find("list").unwrap();
        let content = ui.document().list_content(list).unwrap();
        let initial = ui.document().node(content).children().to_vec();
        assert_eq!(initial.len(), 3);
        assert_eq!(ui.pointer_down(Point::new(100.0, 15.0)), Some(initial[0]));
        ui.pointer_move(Point::new(100.0, 55.0));
        let root_children = ui.document().node(ui.document().root()).children().to_vec();
        assert_eq!(root_children.len(), 2);
        let indicator = *root_children.last().unwrap();
        assert_eq!(
            ui.document().node(indicator).style().position,
            spes_document::Position::Fixed
        );
        assert!(ui.cursor_at(Point::new(100.0, 55.0)) == CursorStyle::Grabbing);
        assert_eq!(ui.pointer_up(Point::new(100.0, 55.0)), None);
        let root_children = ui.document().node(ui.document().root()).children().to_vec();
        assert_eq!(root_children, vec![list]);
        let order: Vec<String> = ui
            .store()
            .expect(&Path::parse("items"))
            .as_list()
            .iter()
            .map(|item| {
                item.get(&spes_data::Segment::Key("id".into()))
                    .unwrap()
                    .as_text()
                    .to_string()
            })
            .collect();
        assert_eq!(order, vec!["b", "a", "c"]);
        let reordered = ui.document().node(content).children().to_vec();
        assert_eq!(reordered, vec![initial[1], initial[0], initial[2]]);
        assert_eq!(ui.store().expect(&Path::parse("reorders")).as_int(), 1);
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::Reorder {
                node,
                from: 0,
                to: 1
            } if *node == list
        )));
        assert!(ui.undo());
        assert_eq!(ui.undo_label(), None);
        let order: Vec<String> = ui
            .store()
            .expect(&Path::parse("items"))
            .as_list()
            .iter()
            .map(|item| {
                item.get(&spes_data::Segment::Key("id".into()))
                    .unwrap()
                    .as_text()
                    .to_string()
            })
            .collect();
        assert_eq!(order, vec!["a", "b", "c"]);
        assert_eq!(ui.store().expect(&Path::parse("reorders")).as_int(), 0);
        let restored = ui.document().node(content).children().to_vec();
        assert_eq!(restored, initial);
        assert_eq!(ui.focused(), Some(initial[0]));
        let alt_down = KeyInput::new(Key::Named(NamedKey::ArrowDown), KeyState::Pressed)
            .with_modifiers(Modifiers {
                alt: true,
                ..Modifiers::default()
            });
        assert_eq!(ui.key(alt_down), None);
        let order: Vec<String> = ui
            .store()
            .expect(&Path::parse("items"))
            .as_list()
            .iter()
            .map(|item| {
                item.get(&spes_data::Segment::Key("id".into()))
                    .unwrap()
                    .as_text()
                    .to_string()
            })
            .collect();
        assert_eq!(order, vec!["b", "a", "c"]);
        assert_eq!(ui.focused(), Some(initial[0]));
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Reorder {
                node,
                from: 0,
                to: 1
            } if *node == list
        )));
    }

    #[test]
    fn move_action_and_programmatic_reorder_share_undo_history() {
        let source = r##"
            [data]
            items = ["a", "b", "c"]

            [actions.rotate]
            move = { path = "items", from = 2, to = 0 }

            [ui]
            width = 180
            height = 120

            [[ui.children]]
            name = "list"
            width = 180
            height = 120
            direction = "row"
            overflow = "scroll"
            for_each = "items"
            item_extent = 60
            reorderable = true

            [[ui.children.children]]
            width = 60
            height = 30
            pointer = true

            [[ui.children.children.children]]
            text = "{item}"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(180.0, 120.0));
        let list = ui.document().find("list").unwrap();
        let content = ui.document().list_content(list).unwrap();
        let initial = ui.document().node(content).children().to_vec();
        assert!(ui.invoke_action("rotate", None));
        let items = |ui: &Ui| -> Vec<String> {
            ui.store()
                .expect(&Path::parse("items"))
                .as_list()
                .iter()
                .map(|item| item.as_text().to_string())
                .collect()
        };
        assert_eq!(items(&ui), vec!["c", "a", "b"]);
        assert_eq!(ui.undo_label(), Some("rotate"));
        assert!(ui.undo());
        assert_eq!(items(&ui), vec!["a", "b", "c"]);
        ui.take_events();
        assert_eq!(ui.pointer_down(Point::new(30.0, 15.0)), Some(initial[0]));
        ui.pointer_move(Point::new(170.0, 15.0));
        assert_eq!(ui.pointer_up(Point::new(170.0, 15.0)), None);
        assert_eq!(items(&ui), vec!["b", "c", "a"]);
        let reordered = ui.document().node(content).children().to_vec();
        assert_eq!(reordered.len(), 3);
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Reorder {
                node,
                from: 0,
                to: 2
            } if *node == list
        )));
        assert_eq!(ui.undo_label(), Some("Reorder"));
        assert!(ui.undo());
        assert_eq!(items(&ui), vec!["a", "b", "c"]);
        assert!(ui.move_list_item(list, 2, 0));
        assert_eq!(items(&ui), vec!["c", "a", "b"]);
        assert!(ui.undo());
        assert_eq!(items(&ui), vec!["a", "b", "c"]);
    }

    #[test]
    fn grid_list_drag_reorder_targets_cell() {
        let source = r##"
            [data]
            items = ["a", "b", "c", "d"]

            [ui]
            width = 160
            height = 120

            [[ui.children]]
            name = "grid"
            width = 160
            height = 120
            direction = "column"
            overflow = "scroll"
            for_each = "items"
            columns = 2
            item_extent = 40
            reorderable = true

            [[ui.children.children]]
            width = 80
            height = 40
            pointer = true

            [[ui.children.children.children]]
            text = "{item}"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(160.0, 120.0));
        let grid = ui.document().find("grid").unwrap();
        let content = ui.document().list_content(grid).unwrap();
        let first = ui.document().node(content).children()[0];
        assert_eq!(ui.pointer_down(Point::new(20.0, 20.0)), Some(first));
        ui.pointer_move(Point::new(100.0, 60.0));
        assert_eq!(ui.pointer_up(Point::new(100.0, 60.0)), None);
        let items: Vec<String> = ui
            .store()
            .expect(&Path::parse("items"))
            .as_list()
            .iter()
            .map(|item| item.as_text().to_string())
            .collect();
        assert_eq!(items, vec!["b", "c", "d", "a"]);
    }

    #[test]
    fn reorder_drag_auto_scrolls_near_edges_and_tracks_pointer() {
        let items: Vec<String> = (0..20).map(|index| format!("\"i{index}\"")).collect();
        let source = format!(
            r##"
            [data]
            items = [{}]

            [ui]
            width = 120
            height = 100

            [[ui.children]]
            name = "list"
            width = 120
            height = 100
            direction = "column"
            overflow = "scroll"
            for_each = "items"
            item_extent = 20
            reorderable = true

            [[ui.children.children]]
            width = "100%"
            height = 20
            pointer = true

            [[ui.children.children.children]]
            text = "{{item}}"
            "##,
            items.join(", ")
        );
        let mut ui = Ui::from_toml(&source, Size::new(120.0, 100.0));
        let list = ui.document().find("list").unwrap();
        let content = ui.document().list_content(list).unwrap();
        let first = ui.document().node(content).children()[0];
        let initial_slots = ui.document().node(content).children().to_vec();
        assert_eq!(ui.scroll_offset(list).unwrap().y, 0.0);
        assert_eq!(ui.pointer_down(Point::new(50.0, 10.0)), Some(first));
        assert!(!ui.is_animating());
        ui.pointer_move(Point::new(50.0, 95.0));
        assert!(ui.is_animating());
        let root_children = ui.document().node(ui.document().root()).children().to_vec();
        assert_eq!(root_children.len(), 2);
        ui.advance(0.1);
        let offset = ui.scroll_offset(list).unwrap().y;
        assert!(offset > 20.0, "auto scroll offset {offset}");
        let scrolled_slots = ui.document().node(content).children().to_vec();
        assert_ne!(scrolled_slots, initial_slots);
        ui.pointer_move(Point::new(50.0, 50.0));
        assert!(!ui.is_animating());
        let stable = ui.scroll_offset(list).unwrap().y;
        ui.advance(0.1);
        assert_eq!(ui.scroll_offset(list).unwrap().y, stable);
        assert_eq!(ui.pointer_up(Point::new(50.0, 50.0)), None);
    }

    #[test]
    fn cross_list_drag_moves_items_in_one_undo_step_and_fires_both_handlers() {
        let source = r##"
            [data]
            left = ["a", "b", "c"]
            right = ["d", "e"]
            left_reorders = 0
            right_reorders = 0

            [actions.left]
            add = { path = "left_reorders", by = 1 }

            [actions.right]
            add = { path = "right_reorders", by = 1 }

            [ui]
            width = 200
            height = 120
            direction = "row"

            [[ui.children]]
            name = "left"
            width = 100
            height = 120
            direction = "column"
            overflow = "scroll"
            for_each = "left"
            item_extent = 30
            reorderable = true
            on_reorder = "left"

            [[ui.children.children]]
            width = "100%"
            height = 30
            pointer = true

            [[ui.children.children.children]]
            text = "{item}"

            [[ui.children]]
            name = "right"
            width = 100
            height = 120
            direction = "column"
            overflow = "scroll"
            for_each = "right"
            item_extent = 30
            reorderable = true
            on_reorder = "right"

            [[ui.children.children]]
            width = "100%"
            height = 30
            pointer = true

            [[ui.children.children.children]]
            text = "{item}"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 120.0));
        let left = ui.document().find("left").unwrap();
        let right = ui.document().find("right").unwrap();
        let left_first = ui
            .document()
            .node(ui.document().list_content(left).unwrap())
            .children()[0];
        let right_content = ui.document().list_content(right).unwrap();
        let right_initial = ui.document().node(right_content).children().to_vec();
        let values = |ui: &Ui, key: &str| -> Vec<String> {
            ui.store()
                .expect(&Path::parse(key))
                .as_list()
                .iter()
                .map(|item| item.as_text().to_string())
                .collect()
        };
        assert_eq!(ui.pointer_down(Point::new(50.0, 15.0)), Some(left_first));
        ui.pointer_move(Point::new(150.0, 40.0));
        assert_eq!(ui.pointer_up(Point::new(150.0, 40.0)), None);
        assert_eq!(values(&ui, "left"), vec!["b", "c"]);
        assert_eq!(values(&ui, "right"), vec!["d", "a", "e"]);
        assert_eq!(ui.store().expect(&Path::parse("left_reorders")).as_int(), 1);
        assert_eq!(
            ui.store().expect(&Path::parse("right_reorders")).as_int(),
            1
        );
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::MoveItem {
                from_list,
                from: 0,
                to_list,
                to: 1,
            } if *from_list == left && *to_list == right
        )));
        assert_eq!(ui.undo_label(), Some("Move item"));
        let moved_right = ui.document().node(right_content).children().to_vec();
        assert_ne!(moved_right, right_initial);
        assert!(ui.undo());
        assert_eq!(values(&ui, "left"), vec!["a", "b", "c"]);
        assert_eq!(values(&ui, "right"), vec!["d", "e"]);
        assert_eq!(ui.store().expect(&Path::parse("left_reorders")).as_int(), 0);
        assert_eq!(
            ui.store().expect(&Path::parse("right_reorders")).as_int(),
            0
        );
        assert_eq!(
            ui.document().node(right_content).children().to_vec(),
            right_initial
        );
        assert!(ui.move_list_item_between(left, 0, right, 2));
        assert_eq!(values(&ui, "left"), vec!["b", "c"]);
        assert_eq!(values(&ui, "right"), vec!["d", "e", "a"]);
        assert!(ui.undo());
        assert_eq!(values(&ui, "left"), vec!["a", "b", "c"]);
        assert_eq!(values(&ui, "right"), vec!["d", "e"]);
    }

    #[test]
    fn touch_long_press_starts_reorder_and_swipe_still_scrolls() {
        let source = r##"
            [data]
            items = ["a", "b", "c", "d", "e", "f"]

            [ui]
            width = 180
            height = 120

            [[ui.children]]
            name = "list"
            width = 180
            height = 120
            direction = "column"
            overflow = "scroll"
            for_each = "items"
            item_extent = 30
            reorderable = true

            [[ui.children.children]]
            width = "100%"
            height = 30
            pointer = true
            focusable = true

            [[ui.children.children.children]]
            text = "{item}"
            "##;
        let items = |ui: &Ui| -> Vec<String> {
            ui.store()
                .expect(&Path::parse("items"))
                .as_list()
                .iter()
                .map(|item| item.as_text().to_string())
                .collect()
        };
        let mut ui = Ui::from_toml(source, Size::new(180.0, 120.0));
        let list = ui.document().find("list").unwrap();
        let root_children = ui.document().node(ui.document().root()).children().to_vec();
        assert_eq!(root_children.len(), 1);
        ui.pointer_event(PointerEvent::touch(
            9,
            PointerPhase::Started,
            Point::new(90.0, 15.0),
            None,
            true,
        ));
        assert!(ui.is_animating());
        ui.advance(0.2);
        let root_children = ui.document().node(ui.document().root()).children().to_vec();
        assert_eq!(root_children.len(), 1);
        ui.pointer_event(PointerEvent::touch(
            9,
            PointerPhase::Moved,
            Point::new(91.0, 16.0),
            None,
            true,
        ));
        ui.advance(0.3);
        let root_children = ui.document().node(ui.document().root()).children().to_vec();
        assert_eq!(root_children.len(), 2);
        let moved = ui.pointer_event(PointerEvent::touch(
            9,
            PointerPhase::Moved,
            Point::new(90.0, 55.0),
            None,
            true,
        ));
        assert!(
            moved
                .iter()
                .any(|event| matches!(event, UiEvent::Pointer { target: Some(target), .. } if *target == list))
        );
        let ended = ui.pointer_event(PointerEvent::touch(
            9,
            PointerPhase::Ended,
            Point::new(90.0, 55.0),
            None,
            true,
        ));
        assert!(!ended.iter().any(|event| matches!(event, UiEvent::Click(_))));
        assert_eq!(items(&ui), vec!["b", "a", "c", "d", "e", "f"]);
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Reorder {
                node,
                from: 0,
                to: 1,
            } if *node == list
        )));
        let root_children = ui.document().node(ui.document().root()).children().to_vec();
        assert_eq!(root_children.len(), 1);

        let mut ui = Ui::from_toml(source, Size::new(180.0, 120.0));
        let list = ui.document().find("list").unwrap();
        ui.pointer_event(PointerEvent::touch(
            4,
            PointerPhase::Started,
            Point::new(90.0, 100.0),
            None,
            true,
        ));
        ui.pointer_event(PointerEvent::touch(
            4,
            PointerPhase::Moved,
            Point::new(90.0, 50.0),
            None,
            true,
        ));
        assert_eq!(items(&ui), vec!["a", "b", "c", "d", "e", "f"]);
        assert!(ui.scroll_offset(list).unwrap().y > 0.0);
        let root_children = ui.document().node(ui.document().root()).children().to_vec();
        assert_eq!(root_children.len(), 1);
        ui.pointer_event(PointerEvent::touch(
            4,
            PointerPhase::Ended,
            Point::new(90.0, 50.0),
            None,
            true,
        ));
        assert!(ui.scroll_offset(list).unwrap().y > 0.0);
    }

    #[test]
    fn semantic_reorder_actions_follow_list_orientation_and_undo() {
        let source = r##"
            [data]
            items = ["a", "b", "c"]

            [ui]
            width = 160
            height = 120

            [[ui.children]]
            name = "list"
            width = 160
            height = 120
            direction = "column"
            overflow = "scroll"
            for_each = "items"
            item_extent = 30
            reorderable = true

            [[ui.children.children]]
            role = "list_item"
            width = "100%"
            height = 30
            pointer = true
            focusable = true

            [[ui.children.children.children]]
            text = "{item}"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(160.0, 120.0));
        let list = ui.document().find("list").unwrap();
        let semantics = ui.semantics();
        let options: Vec<(Option<String>, crate::ReorderOptions)> = semantics
            .nodes
            .iter()
            .filter_map(|node| node.reorder.map(|reorder| (node.label.clone(), reorder)))
            .collect();
        assert_eq!(options.len(), 3);
        let first = semantics
            .nodes
            .iter()
            .find(|node| node.reorder.is_some() && node.label.as_deref() == Some("a"))
            .unwrap();
        let middle = semantics
            .nodes
            .iter()
            .find(|node| node.reorder.is_some() && node.label.as_deref() == Some("b"))
            .unwrap();
        assert_eq!(
            first.reorder,
            Some(crate::ReorderOptions {
                up: false,
                down: true,
                left: false,
                right: false,
            })
        );
        assert_eq!(
            middle.reorder,
            Some(crate::ReorderOptions {
                up: true,
                down: true,
                left: false,
                right: false,
            })
        );
        let first_id = first.id.node().unwrap();
        let middle_id = middle.id.node().unwrap();
        assert!(
            ui.semantic_action(first_id, SemanticAction::Reorder(ReorderDirection::Up))
                .is_none()
        );
        assert_eq!(
            ui.store().expect(&Path::parse("items")).as_list()[0].as_text(),
            "a"
        );
        assert!(
            ui.semantic_action(middle_id, SemanticAction::Reorder(ReorderDirection::Up))
                .is_none()
        );
        let order: Vec<String> = ui
            .store()
            .expect(&Path::parse("items"))
            .as_list()
            .iter()
            .map(|item| item.as_text().to_string())
            .collect();
        assert_eq!(order, vec!["b", "a", "c"]);
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Reorder {
                node,
                from: 1,
                to: 0,
            } if *node == list
        )));
        assert!(ui.undo());
        let order: Vec<String> = ui
            .store()
            .expect(&Path::parse("items"))
            .as_list()
            .iter()
            .map(|item| item.as_text().to_string())
            .collect();
        assert_eq!(order, vec!["a", "b", "c"]);
    }

    #[test]
    fn border_styles_inset_shadows_rounding_hit_and_transitions() {
        let source = r##"
            [ui]
            width = 220
            height = 140
            background = "#000000"

            [[ui.children]]
            name = "box"
            position = "absolute"
            left = 10
            top = 10
            width = 70
            height = 50
            background = "#808080"
            radius = 12
            border_width = 4
            border_style = { top = "dashed", right = "dotted", bottom = "dashed", left = "dotted" }
            box_shadow = { x = 2, y = 3, blur = 4, spread = 1, color = "#112233cc", inset = true }

            [[ui.children]]
            name = "pair"
            position = "absolute"
            left = 150
            top = 10
            width = 40
            height = 30
            border_width = 2
            border_style = ["dashed", "dotted"]

            [[ui.children]]
            name = "clipped"
            position = "absolute"
            left = 100
            top = 70
            width = 60
            height = 60
            pointer = true
            radius = 24
            border_width = 6
            overflow = "hidden"
            background = "#000000"

            [[ui.children.children]]
            name = "inner"
            position = "absolute"
            left = 0
            top = 0
            width = 60
            height = 60
            pointer = true
            background = "#ff0000"

            [[ui.children]]
            name = "animated"
            position = "absolute"
            left = 10
            top = 80
            width = 60
            height = 40
            pointer = true
            border_width = 4
            border_style = "solid"
            box_shadow = { x = 0, y = 2, blur = 0, spread = 0, color = "#000000ff", inset = false }
            transition = { duration_ms = 100, easing = "linear" }

            [ui.children.states.hover]
            border_style = "dashed"
            box_shadow = { x = 0, y = 2, blur = 0, spread = 0, color = "#ff0000ff", inset = true }
            "##;
        let mut ui = Ui::from_toml(source, Size::new(220.0, 140.0));
        let box_id = ui.document().find("box").unwrap();
        let pair_id = ui.document().find("pair").unwrap();
        let clipped = ui.document().find("clipped").unwrap();
        let inner = ui.document().find("inner").unwrap();
        let animated = ui.document().find("animated").unwrap();
        let resolved = ui.resolved(box_id).unwrap();
        assert_eq!(
            resolved.style.border_style,
            spes_document::BorderStyles {
                top: spes_document::BorderStyle::Dashed,
                right: spes_document::BorderStyle::Dotted,
                bottom: spes_document::BorderStyle::Dashed,
                left: spes_document::BorderStyle::Dotted,
            }
        );
        let pair = ui.resolved(pair_id).unwrap();
        assert_eq!(
            pair.style.border_style.top,
            spes_document::BorderStyle::Dashed
        );
        assert_eq!(
            pair.style.border_style.bottom,
            spes_document::BorderStyle::Dashed
        );
        assert_eq!(
            pair.style.border_style.right,
            spes_document::BorderStyle::Dotted
        );
        assert_eq!(
            pair.style.border_style.left,
            spes_document::BorderStyle::Dotted
        );
        let instance = ui
            .scene()
            .instances()
            .iter()
            .find(|instance| instance.rect == [10.0, 10.0, 70.0, 50.0])
            .expect("the styled box paints");
        assert_eq!(instance.border_styles, 153);
        let inset = ui
            .scene()
            .instances()
            .iter()
            .find(|instance| instance.kind == spes_paint::KIND_INSET_SHADOW)
            .expect("the inset shadow paints");
        assert_eq!(inset.shape, [14.0, 14.0, 62.0, 42.0]);
        assert_eq!(inset.radii, [8.0, 8.0, 8.0, 8.0]);
        assert_eq!(inset.params, [2.0, 3.0, 4.0, 1.0]);
        assert_eq!(ui.hit_test(Point::new(102.0, 72.0)), None);
        assert_eq!(ui.hit_test(Point::new(109.0, 79.0)), Some(clipped));
        assert_eq!(ui.hit_test(Point::new(130.0, 100.0)), Some(inner));
        ui.pointer_move(Point::new(30.0, 100.0));
        assert!(ui.is_animating());
        ui.advance(0.04);
        let early = &ui.resolved(animated).unwrap().style;
        assert_eq!(early.border_style.top, spes_document::BorderStyle::Solid);
        assert!(!early.shadows[0].inset);
        ui.advance(0.03);
        let middle = &ui.resolved(animated).unwrap().style;
        assert_eq!(middle.border_style.top, spes_document::BorderStyle::Dashed);
        assert!(middle.shadows[0].inset);
        assert!(middle.shadows[0].color.a > 0.2 && middle.shadows[0].color.a < 0.8);
        assert!(!ui.advance(0.03));
        let end = &ui.resolved(animated).unwrap().style;
        assert_eq!(end.border_style.top, spes_document::BorderStyle::Dashed);
        assert!(end.shadows[0].inset);
        assert_eq!(end.shadows[0].color.a, 1.0);
    }

    #[test]
    fn vector_paths_clip_bounds_hit_test_and_animate() {
        let source = r##"
            [data]
            bound_path = "M 0 0 L 30 0 L 30 30 L 0 30 Z"

            [animations]
            morph = { duration_ms = 100, keyframes = [
                { at = 0, path = "M 0 50 L 50 0 L 100 50 L 50 100 Z", background = "#ff0000" },
                { at = 1, path = "M 10 10 L 90 10 L 90 90 L 10 90 Z", background = "#0000ff" },
            ] }

            [ui]
            width = 320
            height = 220
            background = "#000000"

            [[ui.children]]
            name = "diamond"
            position = "absolute"
            left = 10
            top = 10
            width = 80
            height = 80
            pointer = true
            path = "M 50 0 L 100 50 L 50 100 L 0 50 Z"
            background = { from = "#ff0000", to = "#0000ff", direction = "horizontal" }
            border_width = 4
            border_color = "#00ff00"

            [[ui.children]]
            name = "clipper"
            position = "absolute"
            left = 130
            top = 10
            width = 100
            height = 100
            pointer = true
            clip_path = "M 25 25 L 75 25 L 75 75 L 25 75 Z"

            [[ui.children.children]]
            name = "clipped"
            position = "absolute"
            left = 0
            top = 0
            width = 100
            height = 100
            pointer = true
            background = "#ffffff"

            [[ui.children]]
            name = "bound"
            position = "absolute"
            left = 10
            top = 130
            width = 40
            height = 40
            path = "{bound_path}"
            background = "#ffffff"

            [[ui.children]]
            name = "morphing"
            position = "absolute"
            left = 130
            top = 120
            width = 100
            height = 100
            pointer = true
            path = "M 0 50 L 50 0 L 100 50 L 50 100 Z"
            background = "#ff0000"
            animation = "morph"

            [[ui.children]]
            name = "turned"
            position = "absolute"
            left = 240
            top = 130
            width = 60
            height = 60
            pointer = true
            rotate = 90
            path = "M 0 0 L 60 0 L 60 20 L 0 20 Z"
            background = "#00ff00"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(320.0, 220.0));
        let diamond = ui.document().find("diamond").unwrap();
        let clipper = ui.document().find("clipper").unwrap();
        let clipped = ui.document().find("clipped").unwrap();
        let bound = ui.document().find("bound").unwrap();
        let morphing = ui.document().find("morphing").unwrap();
        let turned = ui.document().find("turned").unwrap();
        assert!(ui.resolved(diamond).unwrap().style.path.is_some());
        assert_eq!(
            ui.bounds(diamond).copied(),
            Some(Rect::new(10.0, 10.0, 100.0, 100.0))
        );
        assert_eq!(ui.hit_test(Point::new(95.0, 50.0)), Some(diamond));
        assert_eq!(ui.hit_test(Point::new(12.0, 12.0)), None);
        assert_eq!(
            ui.bounds(clipper).copied(),
            Some(Rect::new(155.0, 35.0, 50.0, 50.0))
        );
        assert_eq!(ui.hit_test(Point::new(132.0, 12.0)), None);
        assert_eq!(ui.hit_test(Point::new(180.0, 60.0)), Some(clipped));
        assert_eq!(ui.hit_test(Point::new(290.0, 160.0)), Some(turned));
        assert_eq!(ui.hit_test(Point::new(250.0, 160.0)), None);
        let semantics = ui.semantics();
        let semantic_diamond = semantics
            .nodes
            .iter()
            .find(|node| node.id == diamond)
            .unwrap();
        assert_eq!(semantic_diamond.bounds, *ui.bounds(diamond).unwrap());
        assert_eq!(
            ui.bounds(bound).copied(),
            Some(Rect::new(10.0, 130.0, 30.0, 30.0))
        );
        let start = ui.resolved(morphing).unwrap().style.path.clone().unwrap();
        ui.advance(0.05);
        let middle = ui.resolved(morphing).unwrap().style.path.clone().unwrap();
        assert_ne!(middle, start);
        assert_eq!(middle.bounds(), Rect::new(5.0, 5.0, 90.0, 90.0));
        ui.advance(0.05);
        let end = ui.resolved(morphing).unwrap().style.path.clone().unwrap();
        assert_eq!(end.bounds(), Rect::new(10.0, 10.0, 80.0, 80.0));
    }
}
