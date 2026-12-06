//! Global hotkey editor and Win32 virtual-key mapping.
//!
//! Modifiers are edited with checkboxes; "Set key" arms a one-shot capture for
//! the key code. Nothing here registers a hotkey; the controller forwards
//! `EditorEffect::SetHotkeys` to the platform thread.

use egui::{Color32, Ui};
use vibe_core::events::HotkeySlot;
use vibe_core::settings::Hotkey;

use crate::state::{self, UiState};
use crate::{EditorEffect, EditorInput};

pub fn show_window(ctx: &egui::Context, state: &mut UiState, input: &EditorInput) {
    if !state.show_hotkeys {
        return;
    }

    let mut open = state.show_hotkeys;
    let mut changed = false;
    let mut arm: Option<HotkeySlot> = None;

    egui::Window::new("Global hotkeys")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(380.0)
        .show(ctx, |ui| {
            ui.label("These hotkeys control Vibe Aim only.");
            ui.separator();

            // Block edits while a previous configuration is still being applied
            // so a second change cannot race the pending one.
            let pending = state.hotkeys_pending.is_some();
            ui.add_enabled_ui(!pending, |ui| {
                let (slot_changed, slot_arm) =
                    edit_slot(ui, state, HotkeySlot::OpenEditor, "Open editor");
                changed |= slot_changed;
                if slot_arm {
                    arm = Some(HotkeySlot::OpenEditor);
                }

                ui.add_space(4.0);
                let (slot_changed, slot_arm) =
                    edit_slot(ui, state, HotkeySlot::ToggleOverlay, "Toggle overlay");
                changed |= slot_changed;
                if slot_arm {
                    arm = Some(HotkeySlot::ToggleOverlay);
                }
            });

            ui.separator();
            ui.label("Choose modifiers, then click \"Set key\" and press the key.");
            if state.hotkey_capture.is_some() {
                ui.colored_label(
                    Color32::from_rgb(230, 190, 80),
                    "Press a key… (Esc cancels)",
                );
            }
            if state.hotkeys_pending.is_some() {
                ui.weak("Applying hotkeys…");
            }
            if let Some(error) = &state.platform_error {
                ui.colored_label(Color32::from_rgb(235, 100, 100), error.as_str());
            }
        });

    state.show_hotkeys = open;
    if !open {
        state.hotkey_capture = None;
    }
    if let Some(slot) = arm {
        state.hotkey_capture = Some(slot);
    }
    if changed {
        let config = state.hotkeys;
        state.hotkeys_pending = Some(config);
        if !state::emit(state, input, EditorEffect::SetHotkeys(config)) {
            state.hotkeys_pending = None;
            state.hotkeys = input.hotkeys;
        }
    }

    capture_key(ctx, state, input);
}

fn edit_slot(ui: &mut Ui, state: &mut UiState, slot: HotkeySlot, label: &str) -> (bool, bool) {
    let hotkey = match slot {
        HotkeySlot::OpenEditor => &mut state.hotkeys.open_editor,
        HotkeySlot::ToggleOverlay => &mut state.hotkeys.toggle_overlay,
    };

    let mut changed = false;
    let mut arm = false;

    ui.horizontal(|ui| {
        ui.label(label);
        ui.monospace(format_hotkey(hotkey));
        if ui.button("Set key").clicked() {
            arm = true;
        }
    });
    ui.horizontal(|ui| {
        changed |= ui.checkbox(&mut hotkey.modifiers.ctrl, "Ctrl").changed();
        changed |= ui.checkbox(&mut hotkey.modifiers.alt, "Alt").changed();
        changed |= ui.checkbox(&mut hotkey.modifiers.shift, "Shift").changed();
        changed |= ui.checkbox(&mut hotkey.modifiers.win, "Win").changed();
    });

    (changed, arm)
}

fn capture_key(ctx: &egui::Context, state: &mut UiState, input: &EditorInput) {
    if state.modal.is_some() || state.hotkeys_pending.is_some() {
        return;
    }
    let Some(slot) = state.hotkey_capture else {
        return;
    };

    let mut pressed: Option<egui::Key> = None;
    ctx.input(|i| {
        for event in &i.events {
            if let egui::Event::Key {
                key,
                pressed: is_pressed,
                repeat,
                ..
            } = event
            {
                if *is_pressed && !*repeat {
                    pressed = Some(*key);
                    break;
                }
            }
        }
    });

    let Some(key) = pressed else {
        return;
    };
    state.hotkey_capture = None;

    if key == egui::Key::Escape {
        return;
    }
    let Some(vk) = key_to_vk(key) else {
        return;
    };

    match slot {
        HotkeySlot::OpenEditor => state.hotkeys.open_editor.vk = vk,
        HotkeySlot::ToggleOverlay => state.hotkeys.toggle_overlay.vk = vk,
    }

    let config = state.hotkeys;
    state.hotkeys_pending = Some(config);
    if !state::emit(state, input, EditorEffect::SetHotkeys(config)) {
        state.hotkeys_pending = None;
        state.hotkeys = input.hotkeys;
    }
}

fn format_hotkey(hotkey: &Hotkey) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if hotkey.modifiers.ctrl {
        parts.push("Ctrl");
    }
    if hotkey.modifiers.alt {
        parts.push("Alt");
    }
    if hotkey.modifiers.shift {
        parts.push("Shift");
    }
    if hotkey.modifiers.win {
        parts.push("Win");
    }

    let key = vk_label(hotkey.vk);
    if parts.is_empty() {
        key
    } else {
        format!("{}+{}", parts.join("+"), key)
    }
}

fn vk_label(vk: u32) -> String {
    match vk {
        0x08 => "Backspace".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0x1B => "Esc".to_string(),
        0x20 => "Space".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        0x23 => "End".to_string(),
        0x24 => "Home".to_string(),
        0x25 => "Left".to_string(),
        0x26 => "Up".to_string(),
        0x27 => "Right".to_string(),
        0x28 => "Down".to_string(),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        0xBA => ";".to_string(),
        0xBB => "=".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBE => ".".to_string(),
        0xBF => "/".to_string(),
        0xC0 => "`".to_string(),
        0xDB => "[".to_string(),
        0xDC => "\\".to_string(),
        0xDD => "]".to_string(),
        0xDE => "'".to_string(),
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk)
            .map(|character| character.to_string())
            .unwrap_or_else(|| format!("VK 0x{vk:02X}")),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => format!("VK 0x{vk:02X}"),
    }
}

fn key_to_vk(key: egui::Key) -> Option<u32> {
    use egui::Key;

    Some(match key {
        Key::A => 0x41,
        Key::B => 0x42,
        Key::C => 0x43,
        Key::D => 0x44,
        Key::E => 0x45,
        Key::F => 0x46,
        Key::G => 0x47,
        Key::H => 0x48,
        Key::I => 0x49,
        Key::J => 0x4A,
        Key::K => 0x4B,
        Key::L => 0x4C,
        Key::M => 0x4D,
        Key::N => 0x4E,
        Key::O => 0x4F,
        Key::P => 0x50,
        Key::Q => 0x51,
        Key::R => 0x52,
        Key::S => 0x53,
        Key::T => 0x54,
        Key::U => 0x55,
        Key::V => 0x56,
        Key::W => 0x57,
        Key::X => 0x58,
        Key::Y => 0x59,
        Key::Z => 0x5A,

        Key::Num0 => 0x30,
        Key::Num1 => 0x31,
        Key::Num2 => 0x32,
        Key::Num3 => 0x33,
        Key::Num4 => 0x34,
        Key::Num5 => 0x35,
        Key::Num6 => 0x36,
        Key::Num7 => 0x37,
        Key::Num8 => 0x38,
        Key::Num9 => 0x39,

        Key::F1 => 0x70,
        Key::F2 => 0x71,
        Key::F3 => 0x72,
        Key::F4 => 0x73,
        Key::F5 => 0x74,
        Key::F6 => 0x75,
        Key::F7 => 0x76,
        Key::F8 => 0x77,
        Key::F9 => 0x78,
        Key::F10 => 0x79,
        Key::F11 => 0x7A,
        Key::F12 => 0x7B,

        Key::Space => 0x20,
        Key::Enter => 0x0D,
        Key::Tab => 0x09,
        Key::Escape => 0x1B,
        Key::Backspace => 0x08,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::ArrowLeft => 0x25,
        Key::ArrowUp => 0x26,
        Key::ArrowRight => 0x27,
        Key::ArrowDown => 0x28,

        Key::Minus => 0xBD,
        Key::Equals => 0xBB,
        Key::Comma => 0xBC,
        Key::Period => 0xBE,
        Key::Slash => 0xBF,
        Key::Semicolon => 0xBA,
        Key::Quote => 0xDE,
        Key::Backtick => 0xC0,
        Key::OpenBracket => 0xDB,
        Key::CloseBracket => 0xDD,
        Key::Backslash => 0xDC,

        _ => return None,
    })
}
