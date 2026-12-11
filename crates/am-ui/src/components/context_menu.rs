//! Floating context menu (right-click & `...` trigger) and Create Playlist modal.

use crate::app::AppleMusicApp;
use crate::components::icons::{Icon, icon};
use crate::components::widgets::{filled_pill, outlined_pill};
use crate::data::{CardKind, MediaCard};
use crate::theme::{AlphaExt, M3Tokens};
use am_api::{PlaylistTrackInput, Song};
use am_core::QueueItem;
use gpui::{
    Animation, AnimationExt, ClickEvent, Context, Div, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Stateful, div, prelude::*, px,
};
use std::time::Duration;

/// How "Play Now" should start playback for a song context menu.
#[derive(Debug, Clone)]
pub enum SongPlaySource {
    LibrarySong(usize),
    SearchSong(usize),
    CollectionTrack(usize),
}

/// Target entity for the open context menu.
#[derive(Debug, Clone)]
pub enum ContextMenuTarget {
    Song {
        song: Song,
        source: SongPlaySource,
    },
    BulkSongs {
        songs: Vec<Song>,
    },
    Collection {
        card: MediaCard,
    },
    QueueItem {
        /// Absolute index in `PlaybackController`'s queue.
        index: usize,
        item: QueueItem,
        can_move_up: bool,
        can_move_down: bool,
    },
}

/// Active floating context menu state.
#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub position: Point<Pixels>,
    pub target: ContextMenuTarget,
    pub picking_playlist: bool,
}

/// Which text input inside the Create Playlist modal is currently active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaylistModalField {
    #[default]
    Name,
    Description,
}

/// State for the "Create New Playlist" modal dialog.
#[derive(Debug, Clone, Default)]
pub struct CreatePlaylistModal {
    pub name: String,
    pub description: String,
    pub active_field: PlaylistModalField,
    pub seed_tracks: Vec<PlaylistTrackInput>,
    pub seed_label: Option<String>,
    pub submitting: bool,
}

/// Render the floating context menu backdrop + surface at the cursor position.
pub fn render_context_menu(
    app: &AppleMusicApp,
    menu: &ContextMenuState,
    tokens: &M3Tokens,
    viewport: (f32, f32),
    cx: &mut Context<AppleMusicApp>,
) -> Stateful<Div> {
    let menu_w = 244.0f32;
    let estimated_h = if menu.picking_playlist {
        (120.0 + (app.library.playlists.len().min(7) as f32) * 36.0).min(360.0)
    } else {
        290.0
    };
    let x = f32::from(menu.position.x)
        .min((viewport.0 - menu_w - 12.0).max(12.0))
        .max(12.0);
    let y = f32::from(menu.position.y)
        .min((viewport.1 - estimated_h - 12.0).max(12.0))
        .max(12.0);

    let dismiss_left = cx.listener(
        |app: &mut AppleMusicApp, _event: &MouseDownEvent, _window, cx| {
            app.close_context_menu(cx);
        },
    );
    let dismiss_right = cx.listener(
        |app: &mut AppleMusicApp, _event: &MouseDownEvent, _window, cx| {
            app.close_context_menu(cx);
        },
    );

    let mut panel = div()
        .id("context-menu-surface")
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(menu_w))
        .py_1p5()
        .rounded(px(tokens.shape.large))
        .bg(tokens.surface_high())
        .border_1()
        .border_color(tokens.outline_variant().with_alpha(0.75))
        .shadow_lg()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_event, _window, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_event, _window, cx| {
            cx.stop_propagation();
        });

    if menu.picking_playlist {
        panel = render_playlist_picker(app, menu, tokens, panel, cx);
    } else {
        panel = match &menu.target {
            ContextMenuTarget::Song { song, source } => {
                render_song_menu(app, song, source, tokens, panel, cx)
            }
            ContextMenuTarget::BulkSongs { songs } => {
                render_bulk_songs_menu(songs, tokens, panel, cx)
            }
            ContextMenuTarget::Collection { card } => {
                render_collection_menu(app, card, tokens, panel, cx)
            }
            ContextMenuTarget::QueueItem {
                index,
                item,
                can_move_up,
                can_move_down,
            } => render_queue_menu(app, *index, item, *can_move_up, *can_move_down, tokens, panel, cx),
        };
    }

    let animated_panel = panel.with_animation(
        ("ctx-menu-enter", app.context_menu_anim_id),
        Animation::new(Duration::from_millis(120)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
        |el, delta| el.opacity(0.2 + 0.8 * delta).mt(px(-6.0 * (1.0 - delta))),
    );

    div()
        .id("context-menu-backdrop")
        .absolute()
        .inset_0()
        .on_mouse_down(MouseButton::Left, dismiss_left)
        .on_mouse_down(MouseButton::Right, dismiss_right)
        .child(animated_panel)
}

fn menu_header(tokens: &M3Tokens, title: &str, subtitle: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(tokens.outline_variant().with_alpha(0.35))
        .child(
            div()
                .text_size(px(tokens.type_scale.label_large))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.fg())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(tokens.type_scale.label_small))
                .text_color(tokens.fg_variant())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(subtitle.to_string()),
        )
}

fn menu_divider(tokens: &M3Tokens) -> Div {
    div()
        .my_1()
        .h(px(1.0))
        .w_full()
        .bg(tokens.outline_variant().with_alpha(0.35))
}

fn menu_row(
    id: impl Into<gpui::ElementId>,
    tokens: &M3Tokens,
    ic: Icon,
    label: &str,
    accent: bool,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let fg = if accent { tokens.accent() } else { tokens.fg() };
    let ic_color = if accent {
        tokens.accent()
    } else {
        tokens.fg_variant()
    };
    let hover = tokens.fg().with_alpha(0.08);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2p5()
        .mx_1p5()
        .px_2p5()
        .py_2()
        .rounded(px(tokens.shape.small))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(on_click)
        .child(icon(ic, 15.0, ic_color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(tokens.type_scale.body_medium))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.to_string()),
        )
}

fn render_song_menu(
    app: &AppleMusicApp,
    song: &Song,
    source: &SongPlaySource,
    tokens: &M3Tokens,
    mut panel: Stateful<Div>,
    cx: &mut Context<AppleMusicApp>,
) -> Stateful<Div> {
    let fav_key = song.playable_id().to_string();
    let is_fav = app.is_favorite(&fav_key);

    let play_source = source.clone();
    let on_play_now = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        match play_source {
            SongPlaySource::LibrarySong(idx) => app.play_library_song(idx, cx),
            SongPlaySource::SearchSong(idx) => app.play_search_song(idx, cx),
            SongPlaySource::CollectionTrack(idx) => app.play_active_collection(idx, false, cx),
        }
    });

    let song_next = song.clone();
    let on_play_next = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.enqueue_song_next(&song_next, cx);
    });

    let song_back = song.clone();
    let on_add_queue = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.enqueue_song_back(&song_back, cx);
    });

    let song_fav = song.clone();
    let on_fav = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.toggle_song_favorite(&song_fav, cx);
    });

    let on_pick_playlist = cx.listener(|app, _e: &ClickEvent, _w, cx| {
        app.open_context_playlist_picker(cx);
    });

    panel = panel
        .child(menu_header(
            tokens,
            &song.attributes.name,
            &song.attributes.artist_name,
        ))
        .child(menu_row("ctx-play-now", tokens, Icon::Play, "Play Now", false, on_play_now))
        .child(menu_row("ctx-play-next", tokens, Icon::ListPlus, "Play Next", false, on_play_next))
        .child(menu_row("ctx-add-queue", tokens, Icon::Queue, "Add to Queue", false, on_add_queue))
        .child(menu_divider(tokens))
        .child(menu_row(
            "ctx-favorite",
            tokens,
            if is_fav { Icon::HeartFilled } else { Icon::Heart },
            if is_fav { "Unfavorite" } else { "Favorite" },
            is_fav,
            on_fav,
        ))
        .child(menu_row(
            "ctx-add-playlist",
            tokens,
            Icon::Plus,
            "Add to Playlist\u{2026}",
            false,
            on_pick_playlist,
        ));

    if !song.is_library() {
        let song_lib = song.clone();
        let on_add_lib = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
            app.close_context_menu(cx);
            app.add_song_to_library(&song_lib, cx);
        });
        panel = panel.child(menu_row(
            "ctx-add-library",
            tokens,
            Icon::Library,
            "Add to Library",
            false,
            on_add_lib,
        ));
    }

    panel
}

fn render_bulk_songs_menu(
    songs: &[Song],
    tokens: &M3Tokens,
    panel: Stateful<Div>,
    cx: &mut Context<AppleMusicApp>,
) -> Stateful<Div> {
    let count = songs.len();
    let on_play_next = cx.listener(|app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.enqueue_selected_collection_tracks(true, cx);
    });
    let on_add_queue = cx.listener(|app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.enqueue_selected_collection_tracks(false, cx);
    });
    let on_fav = cx.listener(|app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.favorite_selected_collection_tracks(cx);
    });
    let on_pick_playlist = cx.listener(|app, _e: &ClickEvent, _w, cx| {
        app.open_context_playlist_picker(cx);
    });
    let on_clear = cx.listener(|app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.clear_collection_selection(cx);
    });

    panel
        .child(menu_header(
            tokens,
            &format!("{count} tracks selected"),
            "Bulk actions",
        ))
        .child(menu_row("ctx-bulk-next", tokens, Icon::ListPlus, "Play Next", false, on_play_next))
        .child(menu_row("ctx-bulk-queue", tokens, Icon::Queue, "Add to Queue", false, on_add_queue))
        .child(menu_divider(tokens))
        .child(menu_row("ctx-bulk-fav", tokens, Icon::Heart, "Favorite All", false, on_fav))
        .child(menu_row(
            "ctx-bulk-playlist",
            tokens,
            Icon::Plus,
            "Add to Playlist\u{2026}",
            false,
            on_pick_playlist,
        ))
        .child(menu_divider(tokens))
        .child(menu_row("ctx-bulk-clear", tokens, Icon::Close, "Clear Selection", false, on_clear))
}

fn render_collection_menu(
    app: &AppleMusicApp,
    card: &MediaCard,
    tokens: &M3Tokens,
    mut panel: Stateful<Div>,
    cx: &mut Context<AppleMusicApp>,
) -> Stateful<Div> {
    let is_fav = app.is_favorite(&card.id);

    let c1 = card.clone();
    let on_play = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.quick_play_collection(c1.clone(), cx);
    });
    let c2 = card.clone();
    let on_shuffle = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.shuffle_play_collection(c2.clone(), cx);
    });
    let c3 = card.clone();
    let on_next = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.enqueue_collection(c3.clone(), true, cx);
    });
    let c4 = card.clone();
    let on_later = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.enqueue_collection(c4.clone(), false, cx);
    });

    panel = panel
        .child(menu_header(tokens, &card.title, &card.subtitle))
        .child(menu_row("ctx-col-play", tokens, Icon::Play, "Play Now", false, on_play))
        .child(menu_row("ctx-col-shuffle", tokens, Icon::Shuffle, "Shuffle", false, on_shuffle))
        .child(menu_row("ctx-col-next", tokens, Icon::ListPlus, "Play Next", false, on_next))
        .child(menu_row("ctx-col-queue", tokens, Icon::Queue, "Add to Queue", false, on_later));

    if card.kind == CardKind::Album {
        let c_fav = card.clone();
        let on_fav = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
            app.close_context_menu(cx);
            app.toggle_album_favorite(&c_fav, cx);
        });
        panel = panel.child(menu_divider(tokens)).child(menu_row(
            "ctx-col-fav",
            tokens,
            if is_fav { Icon::HeartFilled } else { Icon::Heart },
            if is_fav { "Unfavorite Album" } else { "Favorite Album" },
            is_fav,
            on_fav,
        ));
    }

    if !card.is_library && matches!(card.kind, CardKind::Album | CardKind::Playlist) {
        let c_lib = card.clone();
        let on_lib = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
            app.close_context_menu(cx);
            app.add_collection_to_library(&c_lib, cx);
        });
        panel = panel.child(menu_row(
            "ctx-col-lib",
            tokens,
            Icon::Library,
            "Add to Library",
            false,
            on_lib,
        ));
    }

    panel
}

#[allow(clippy::too_many_arguments)]
fn render_queue_menu(
    app: &AppleMusicApp,
    index: usize,
    item: &QueueItem,
    can_move_up: bool,
    can_move_down: bool,
    tokens: &M3Tokens,
    mut panel: Stateful<Div>,
    cx: &mut Context<AppleMusicApp>,
) -> Stateful<Div> {
    let is_fav = app.is_favorite(&item.track.track_id);

    let on_play = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.play_queue_index(index, cx);
    });
    let on_move_top = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.move_queue_item_to_top(index, cx);
    });
    let on_move_up = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.move_queue_item(index, index.saturating_sub(1), cx);
    });
    let on_move_down = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.move_queue_item(index, index + 1, cx);
    });
    let item_fav = item.clone();
    let on_fav = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.toggle_queue_item_favorite(&item_fav, cx);
    });
    let on_pick_playlist = cx.listener(|app, _e: &ClickEvent, _w, cx| {
        app.open_context_playlist_picker(cx);
    });
    let on_remove = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
        app.close_context_menu(cx);
        app.remove_from_queue(index, cx);
    });

    panel = panel
        .child(menu_header(tokens, &item.title, &item.artist))
        .child(menu_row("ctx-q-play", tokens, Icon::Play, "Play Now", false, on_play));

    if can_move_up {
        panel = panel
            .child(menu_row("ctx-q-top", tokens, Icon::ListPlus, "Play Next (Top)", false, on_move_top))
            .child(menu_row("ctx-q-up", tokens, Icon::SkipBack, "Move Up", false, on_move_up));
    }
    if can_move_down {
        panel = panel.child(menu_row(
            "ctx-q-down",
            tokens,
            Icon::SkipForward,
            "Move Down",
            false,
            on_move_down,
        ));
    }

    panel
        .child(menu_divider(tokens))
        .child(menu_row(
            "ctx-q-fav",
            tokens,
            if is_fav { Icon::HeartFilled } else { Icon::Heart },
            if is_fav { "Unfavorite" } else { "Favorite" },
            is_fav,
            on_fav,
        ))
        .child(menu_row(
            "ctx-q-playlist",
            tokens,
            Icon::Plus,
            "Add to Playlist\u{2026}",
            false,
            on_pick_playlist,
        ))
        .child(menu_divider(tokens))
        .child(menu_row(
            "ctx-q-remove",
            tokens,
            Icon::Trash,
            "Remove from Queue",
            true,
            on_remove,
        ))
}

fn render_playlist_picker(
    app: &AppleMusicApp,
    menu: &ContextMenuState,
    tokens: &M3Tokens,
    mut panel: Stateful<Div>,
    cx: &mut Context<AppleMusicApp>,
) -> Stateful<Div> {
    let track_inputs: (Vec<PlaylistTrackInput>, Option<String>) = match &menu.target {
        ContextMenuTarget::Song { song, .. } => {
            let input = if song.is_library() {
                PlaylistTrackInput::library_song(song.id.clone())
            } else {
                PlaylistTrackInput::catalog_song(song.playable_id().to_string())
            };
            (vec![input], Some(format!("\"{}\"", song.attributes.name)))
        }
        ContextMenuTarget::BulkSongs { songs } => {
            let inputs = songs
                .iter()
                .map(|song| {
                    if song.is_library() {
                        PlaylistTrackInput::library_song(song.id.clone())
                    } else {
                        PlaylistTrackInput::catalog_song(song.playable_id().to_string())
                    }
                })
                .collect();
            let count = songs.len();
            (
                inputs,
                Some(format!("{count} track{}", if count == 1 { "" } else { "s" })),
            )
        }
        ContextMenuTarget::QueueItem { item, .. } => {
            let input = if item.track.is_library {
                PlaylistTrackInput::library_song(item.track.track_id.clone())
            } else {
                PlaylistTrackInput::catalog_song(item.track.track_id.clone())
            };
            (vec![input], Some(format!("\"{}\"", item.title)))
        }
        ContextMenuTarget::Collection { .. } => (Vec::new(), None),
    };

    let on_new = {
        let (tracks, label) = track_inputs.clone();
        cx.listener(move |app, _e: &ClickEvent, window, cx| {
            app.close_context_menu(cx);
            app.clear_collection_selection(cx);
            let seed_label = label.clone().map(|l| format!("Includes {l}"));
            app.open_create_playlist_modal(tracks.clone(), seed_label, window, cx);
        })
    };

    panel = panel
        .child(menu_header(
            tokens,
            "Add to Playlist",
            "Pick a playlist or create a new one",
        ))
        .child(menu_row(
            "ctx-pl-new",
            tokens,
            Icon::Plus,
            "New Playlist\u{2026}",
            true,
            on_new,
        ))
        .child(menu_divider(tokens));

    let mut list = div()
        .id("ctx-pl-list")
        .flex()
        .flex_col()
        .max_h(px(220.0))
        .overflow_y_scroll();

    if app.library.playlists.is_empty() {
        list = list.child(
            div()
                .px_3()
                .py_2()
                .text_size(px(tokens.type_scale.body_small))
                .text_color(tokens.fg_variant())
                .child("No playlists cached yet"),
        );
    } else {
        for (idx, pl) in app.library.playlists.iter().enumerate() {
            let pl_id = pl.id.clone();
            let pl_name = pl.attributes.name.clone();
            let (tracks, label) = track_inputs.clone();
            let on_pick = cx.listener(move |app, _e: &ClickEvent, _w, cx| {
                app.close_context_menu(cx);
                app.clear_collection_selection(cx);
                if !tracks.is_empty() {
                    let desc = label.clone().unwrap_or_else(|| "tracks".to_string());
                    app.add_tracks_to_playlist(pl_id.clone(), pl_name.clone(), tracks.clone(), desc, cx);
                }
            });
            list = list.child(menu_row(
                ("ctx-pl-item", idx),
                tokens,
                Icon::Queue,
                &pl.attributes.name,
                false,
                on_pick,
            ));
        }
    }

    panel.child(list)
}

/// Render the centered "Create Playlist" modal dialog.
pub fn render_create_playlist_modal(
    app: &AppleMusicApp,
    modal: &CreatePlaylistModal,
    tokens: &M3Tokens,
    cx: &mut Context<AppleMusicApp>,
) -> Stateful<Div> {
    let dismiss = cx.listener(
        |app: &mut AppleMusicApp, _e: &MouseDownEvent, _w, cx| {
            app.close_create_playlist_modal(cx);
        },
    );
    let cancel = cx.listener(|app: &mut AppleMusicApp, _e: &ClickEvent, _w, cx| {
        app.close_create_playlist_modal(cx);
    });
    let submit = cx.listener(|app: &mut AppleMusicApp, _e: &ClickEvent, _w, cx| {
        app.submit_create_playlist(cx);
    });
    let focus_name = cx.listener(|app: &mut AppleMusicApp, _e: &ClickEvent, window, cx| {
        app.focus_playlist_modal_field(PlaylistModalField::Name, window, cx);
    });
    let focus_desc = cx.listener(|app: &mut AppleMusicApp, _e: &ClickEvent, window, cx| {
        app.focus_playlist_modal_field(PlaylistModalField::Description, window, cx);
    });
    let on_key = cx.listener(
        |app: &mut AppleMusicApp, event: &KeyDownEvent, _window, cx| {
            app.handle_playlist_modal_key(event, cx);
        },
    );

    let name_active = modal.active_field == PlaylistModalField::Name;
    let desc_active = modal.active_field == PlaylistModalField::Description;

    let name_text = if modal.name.is_empty() {
        if name_active {
            "|".to_string()
        } else {
            "My Playlist".to_string()
        }
    } else if name_active {
        format!("{}|", modal.name)
    } else {
        modal.name.clone()
    };

    let desc_text = if modal.description.is_empty() {
        if desc_active {
            "|".to_string()
        } else {
            "Optional description".to_string()
        }
    } else if desc_active {
        format!("{}|", modal.description)
    } else {
        modal.description.clone()
    };

    let mut card = div()
        .id("create-playlist-card")
        .w(px(420.0))
        .p_6()
        .rounded(px(tokens.shape.extra_large))
        .bg(tokens.surface_high())
        .border_1()
        .border_color(tokens.outline_variant().with_alpha(0.75))
        .shadow_lg()
        .flex()
        .flex_col()
        .gap_4()
        .track_focus(&app.playlist_modal_focus)
        .on_key_down(on_key)
        .on_mouse_down(MouseButton::Left, |_e, _w, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(tokens.type_scale.headline_small))
                        .font_weight(FontWeight::BOLD)
                        .text_color(tokens.fg())
                        .child("New Playlist"),
                ),
        );

    if let Some(seed) = modal.seed_label.as_deref() {
        card = card.child(
            div()
                .text_size(px(tokens.type_scale.body_small))
                .text_color(tokens.accent())
                .child(seed.to_string()),
        );
    }

    card = card
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_size(px(tokens.type_scale.label_medium))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.fg_variant())
                        .child("Name"),
                )
                .child(
                    div()
                        .id("playlist-name-input")
                        .px_3p5()
                        .py_2p5()
                        .rounded(px(tokens.shape.medium))
                        .bg(tokens.surface_low())
                        .border_1()
                        .border_color(if name_active {
                            tokens.accent()
                        } else {
                            tokens.outline_variant().with_alpha(0.6)
                        })
                        .cursor_text()
                        .on_click(focus_name)
                        .text_size(px(tokens.type_scale.body_medium))
                        .text_color(if modal.name.is_empty() && !name_active {
                            tokens.fg_variant()
                        } else {
                            tokens.fg()
                        })
                        .child(name_text),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_size(px(tokens.type_scale.label_medium))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.fg_variant())
                        .child("Description"),
                )
                .child(
                    div()
                        .id("playlist-desc-input")
                        .px_3p5()
                        .py_2p5()
                        .rounded(px(tokens.shape.medium))
                        .bg(tokens.surface_low())
                        .border_1()
                        .border_color(if desc_active {
                            tokens.accent()
                        } else {
                            tokens.outline_variant().with_alpha(0.6)
                        })
                        .cursor_text()
                        .on_click(focus_desc)
                        .text_size(px(tokens.type_scale.body_medium))
                        .text_color(if modal.description.is_empty() && !desc_active {
                            tokens.fg_variant()
                        } else {
                            tokens.fg()
                        })
                        .child(desc_text),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_3()
                .pt_2()
                .child(outlined_pill("playlist-cancel", tokens, "Cancel").on_click(cancel))
                .child(
                    filled_pill(
                        "playlist-submit",
                        tokens,
                        if modal.submitting { "Creating\u{2026}" } else { "Create" },
                    )
                    .on_click(submit),
                ),
        );

    let animated_card = card.with_animation(
        ("playlist-modal-enter", app.modal_anim_id),
        Animation::new(Duration::from_millis(160)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
        |el, delta| el.opacity(0.2 + 0.8 * delta).mt(px(10.0 * (1.0 - delta))),
    );

    div()
        .id("create-playlist-backdrop")
        .absolute()
        .inset_0()
        .bg(tokens.canvas().with_alpha(0.65))
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, dismiss)
        .child(animated_card)
}
