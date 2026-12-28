use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::settings::AppSettings;
use crate::theme;

const PREVIEW_CHARS: usize = 140;

struct NoteEntry {
    stem: String,
    txt_path: PathBuf,
    label: String,
    preview: String,
}

pub struct NotesScreen {
    entries: Vec<NoteEntry>,
    selected: Option<usize>,
    editor: Entity<TextareaState>,
    status: String,
}

impl NotesScreen {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| TextareaState::new(window, cx));
        let mut this = Self {
            entries: Vec::new(),
            selected: None,
            editor,
            status: String::new(),
        };
        this.refresh(window, cx);
        this
    }

    /// Persist the current editor contents to the selected note's `.txt` file.
    /// Called explicitly by the Save button and automatically when switching notes/tabs.
    pub fn save_current(&mut self, cx: &mut Context<Self>, announce: bool) {
        let Some(index) = self.selected else {
            return;
        };
        let text = self.editor.read(cx).value().to_string();
        let txt_path = self.entries[index].txt_path.clone();
        match write_text_file(&txt_path, &text) {
            Ok(()) => {
                self.entries[index].preview = make_preview(&text);
                if announce {
                    self.status = format!("Saved {}", txt_path.display());
                }
            }
            Err(err) => {
                self.status = format!("Could not save {}: {err}", txt_path.display());
            }
        }
    }

    /// Re-scan the saved notes folder so new transcripts appear after recording.
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_current(cx, false);
        let keep_stem = self
            .selected
            .and_then(|index| self.entries.get(index))
            .map(|e| e.stem.clone());
        let notes_dir = AppSettings::load().notes_dir;
        self.entries = list_notes(&notes_dir);
        self.selected = keep_stem
            .and_then(|stem| self.entries.iter().position(|e| e.stem == stem));

        if let Some(index) = self.selected {
            self.load_editor(index, window, cx);
            self.status = format!("{} recording(s) in {}", self.entries.len(), notes_dir.display());
        } else {
            self.editor
                .update(cx, |editor, cx| editor.set_value("", window, cx));
            self.status = if self.entries.is_empty() {
                format!("No recordings yet in {}. Record a lecture first.", notes_dir.display())
            } else {
                format!(
                    "{} recording(s) in {} — select one to read or edit",
                    self.entries.len(),
                    notes_dir.display()
                )
            };
        }
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected == Some(index) {
            return;
        }
        self.save_current(cx, false);
        self.selected = Some(index);
        self.load_editor(index, window, cx);
        self.status = format!("Opened {}", self.entries[index].stem);
    }

    fn load_editor(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = fs::read_to_string(&self.entries[index].txt_path).unwrap_or_default();
        self.editor
            .update(cx, |editor, cx| editor.set_value(text, window, cx));
    }

    fn editor_text(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    fn copy_transcript(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            self.status = "Select a recording first.".to_string();
            return;
        }
        let text = self.editor_text(cx);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status = "Copied transcript to clipboard.".to_string();
    }

    fn export(&mut self, ext: &str, cx: &mut Context<Self>) {
        let Some(index) = self.selected else {
            self.status = "Select a recording first.".to_string();
            return;
        };
        let stem = &self.entries[index].stem;
        let text = self.editor_text(cx);
        let content = if ext == "md" {
            format!("# {stem}\n\n{text}")
        } else {
            text
        };
        let path = AppSettings::load()
            .notes_dir
            .join("exports")
            .join(format!("{stem}.{ext}"));
        match write_text_file(&path, &content) {
            Ok(()) => self.status = format!("Exported {}", path.display()),
            Err(err) => self.status = format!("Could not export: {err}"),
        }
    }
}

impl Render for NotesScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected_stem = self
            .selected
            .and_then(|index| self.entries.get(index))
            .map(|e| e.stem.as_str());
        let has_selection = self.selected.is_some();
        let count = self.entries.len();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BACKGROUND))
            .text_color(rgb(theme::TEXT))
            .p(px(theme::PAD))
            .gap(px(theme::GAP))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("Notes"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::SECONDARY_TEXT))
                            .child(format!(
                                "{count} recording(s) in {}",
                                AppSettings::load().notes_dir.display()
                            )),
                    ),
            )
            // Actions
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Button::new("notes-refresh")
                            .label("Refresh")
                            .rounded(px(theme::RADIUS_SM))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.refresh(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("notes-save")
                            .primary()
                            .label("Save")
                            .rounded(px(theme::RADIUS_SM))
                            .on_click(cx.listener(|view, _, _, cx| {
                                if view.selected.is_none() {
                                    view.status = "Select a recording first.".to_string();
                                } else {
                                    view.save_current(cx, true);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("notes-copy")
                            .label("Copy")
                            .rounded(px(theme::RADIUS_SM))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.copy_transcript(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("notes-export-txt")
                            .label("Export .txt")
                            .rounded(px(theme::RADIUS_SM))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.export("txt", cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("notes-export-md")
                            .label("Export .md")
                            .rounded(px(theme::RADIUS_SM))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.export("md", cx);
                                cx.notify();
                            })),
                    ),
            )
            // Two-column body: recording list + transcript editor.
            .child(
                div()
                    .flex()
                    .flex_1()
                    .gap(px(theme::GAP))
                    .min_h(px(320.))
                    .child(
                        theme::panel()
                            .w(px(280.))
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .p(px(10.))
                            .overflow_y_scrollbar()
                            .children(self.entries.iter().enumerate().map(|(index, entry)| {
                                let active = Some(entry.stem.as_str()) == selected_stem;
                                div()
                                    .id(("note", index))
                                    .px(px(12.))
                                    .py(px(10.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if active { rgb(theme::PRIMARY) } else { rgb(theme::PANEL) })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(theme::PRIMARY)
                                    } else {
                                        rgb(theme::BORDER)
                                    })
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.select(index, window, cx);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if active {
                                                rgb(theme::WHITE)
                                            } else {
                                                rgb(theme::TEXT)
                                            })
                                            .child(entry.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if active {
                                                rgb(theme::WHITE)
                                            } else {
                                                rgb(theme::SECONDARY_TEXT)
                                            })
                                            .child(entry.preview.clone()),
                                    )
                            }))
                            .when(self.entries.is_empty(), |this| {
                                this.child(
                                    div()
                                        .p(px(12.))
                                        .text_sm()
                                        .text_color(rgb(theme::DISABLED_TEXT))
                                        .child("No recordings yet."),
                                )
                            }),
                    )
                    .child(
                        theme::panel()
                            .flex()
                            .flex_1()
                            .flex_col()
                            .gap(px(10.))
                            .p(px(16.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(theme::SECONDARY_TEXT))
                                    .child(if has_selection {
                                        format!(
                                            "Transcript — {}",
                                            self.entries[self.selected.unwrap()].stem
                                        )
                                    } else {
                                        "Transcript".to_string()
                                    }),
                            )
                            .child(
                                Textarea::new(&self.editor)
                                    .h(px(340.))
                                    .appearance(true)
                                    .bordered(true)
                                    .bg(rgb(theme::PANEL))
                                    .border_color(rgb(theme::BORDER))
                                    .rounded(px(theme::RADIUS_SM))
                                    .font_family(theme::FONT),
                            )
                            .when(!has_selection, |this| {
                                this.child(
                                    div()
                                        .text_sm()
                                        .text_color(rgb(theme::DISABLED_TEXT))
                                        .child("Select a recording to read and edit its transcript."),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(theme::SECONDARY_TEXT))
                    .child(self.status.clone()),
            )
    }
}

/// List WAV recordings (and their matching `.txt` transcripts) in `dir`, newest first.
fn list_notes(dir: &Path) -> Vec<NoteEntry> {
    let mut entries = Vec::new();
    if let Ok(read_dir) = fs::read_dir(dir) {
        for item in read_dir.flatten() {
            let path = item.path();
            if path.extension().and_then(|e| e.to_str()) != Some("wav") {
                continue;
            }
            let Some(stem) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let txt_path = path.with_extension("txt");
            let text = fs::read_to_string(&txt_path).unwrap_or_default();
            let stamp = stem
                .strip_prefix("recording-")
                .and_then(|s| s.parse::<u64>().ok());
            let label = match stamp {
                Some(secs) => format!("{stem}  ·  {}", format_age(secs)),
                None => stem.clone(),
            };
            entries.push(NoteEntry {
                stem,
                txt_path,
                label,
                preview: make_preview(&text),
            });
        }
    }
    // Recording names end in a Unix timestamp, so descending order is newest first.
    entries.sort_by(|a, b| b.stem.cmp(&a.stem));
    entries
}

fn write_text_file(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)
}

fn make_preview(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.is_empty() {
        return "(no transcript yet)".to_string();
    }
    let mut out: String = flat.chars().take(PREVIEW_CHARS).collect();
    if flat.chars().count() > PREVIEW_CHARS {
        out.push('…');
    }
    out
}

fn format_age(stamp_secs: u64) -> String {
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return "unknown date".to_string();
    };
    let elapsed = now.as_secs().saturating_sub(stamp_secs);
    if elapsed < 60 {
        "just now".to_string()
    } else if elapsed < 3600 {
        format!("{} min ago", elapsed / 60)
    } else if elapsed < 86_400 {
        format!("{} h ago", elapsed / 3600)
    } else {
        format!("{} days ago", elapsed / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn preview_collapses_whitespace_and_truncates() {
        assert_eq!(make_preview(""), "(no transcript yet)");
        assert_eq!(make_preview("  hello\n  world  "), "hello world");
        let long = make_preview(&"a".repeat(200));
        assert_eq!(long.chars().count(), PREVIEW_CHARS + 1);
        assert!(long.ends_with('…'));
    }

    #[::core::prelude::v1::test]
    fn age_is_human_readable() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(format_age(now), "just now");
        assert_eq!(format_age(now - 120), "2 min ago");
        assert_eq!(format_age(now - 7200), "2 h ago");
        assert_eq!(format_age(now - 172_800), "2 days ago");
    }

    #[::core::prelude::v1::test]
    fn export_paths_and_contents_are_written() {
        let dir = std::env::temp_dir().join("lecture-notes-notes-test");
        let _ = fs::remove_dir_all(&dir);
        let stem = "recording-123";
        let txt = dir.join(format!("{stem}.txt"));
        write_text_file(&txt, "hello").unwrap();
        assert_eq!(fs::read_to_string(&txt).unwrap(), "hello");

        let md = dir.join("exports").join(format!("{stem}.md"));
        write_text_file(&md, &format!("# {stem}\n\nhello")).unwrap();
        assert_eq!(fs::read_to_string(&md).unwrap(), "# recording-123\n\nhello");
        let _ = fs::remove_dir_all(&dir);
    }

    #[::core::prelude::v1::test]
    fn list_notes_reads_only_the_configured_folder_newest_first() {
        let dir = std::env::temp_dir().join("lecture-notes-list-notes-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        write_text_file(&dir.join("recording-100.wav"), "audio").unwrap();
        write_text_file(&dir.join("recording-100.txt"), "first note").unwrap();
        write_text_file(&dir.join("recording-200.wav"), "audio").unwrap();
        write_text_file(&dir.join("recording-200.txt"), "second note").unwrap();
        write_text_file(&dir.join("unrelated.txt"), "not a recording").unwrap();

        let found = list_notes(&dir);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].stem, "recording-200");
        assert_eq!(found[0].preview, "second note");
        assert_eq!(found[0].txt_path, dir.join("recording-200.txt"));
        assert_eq!(found[1].stem, "recording-100");
        assert_eq!(found[1].preview, "first note");

        let empty = dir.join("empty");
        assert!(list_notes(&empty).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
