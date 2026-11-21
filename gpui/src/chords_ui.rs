#[cfg(windows)]
use std::sync::Mutex;

#[cfg(windows)]
use gpui_kit::component::{h_flex, ActiveTheme as _};
#[cfg(windows)]
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::AppView;

#[cfg(windows)]
use openmouse_chords::{hook_status, update_config, ChordAction, ChordsConfig, HookStatus};

#[cfg(windows)]
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

#[cfg(not(windows))]
pub fn render_chords_settings(_app: &AppView, _cx: &mut Context<AppView>) -> Option<AnyElement> {
    None
}

#[cfg(windows)]
pub fn render_chords_settings(_app: &AppView, cx: &mut Context<AppView>) -> Option<AnyElement> {
    let cfg = openmouse_chords::get_config();

    Some(
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(render_header(cx))
            .children(render_status_lines(cx))
            .child(div().h(px(1.)).w_full().bg(cx.theme().border))
            .child(render_enable_row(cfg.enabled, cx))
            .when(cfg.enabled, |section| {
                section
                    .child(render_resume_row(cfg.resume_autoscroll, cx))
                    .child(render_deadzone_row(&cfg, cx))
                    .children(render_combo_rows(&cfg, cx))
            })
            .child(render_overlay_block(&cfg, cx))
            .into_any_element(),
    )
}

#[cfg(windows)]
fn render_combo_rows(cfg: &ChordsConfig, cx: &mut Context<AppView>) -> Vec<AnyElement> {
    vec![
        // Combo 1: Middle Click + Right Click
        render_combo_row(
            "Middle Click + Right Click",
            "What happens when holding Middle Click and clicking Right Click.",
            "mr",
            cfg.middle_right,
            cx,
            |action, cx| apply_change(cx, |c| c.middle_right = action),
        ),
        // Combo 2: Middle Click + Button 4 (Back)
        render_combo_row(
            "Middle Click + Button 4 (Back)",
            "Bottom thumb button while holding Middle Click.",
            "m4",
            cfg.middle_btn4,
            cx,
            |action, cx| apply_change(cx, |c| c.middle_btn4 = action),
        ),
        // Combo 3: Middle Click + Button 5 (Forward)
        render_combo_row(
            "Middle Click + Button 5 (Forward)",
            "Top thumb button while holding Middle Click.",
            "m5",
            cfg.middle_btn5,
            cx,
            |action, cx| apply_change(cx, |c| c.middle_btn5 = action),
        ),
        // Combo 4: Middle Click + Left Click
        render_combo_row(
            "Middle Click + Left Click (Optional)",
            "Left click while holding Middle Click.",
            "ml",
            cfg.middle_left,
            cx,
            |action, cx| apply_change(cx, |c| c.middle_left = action),
        ),
    ]
}

#[cfg(windows)]
fn render_header(cx: &mut Context<AppView>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Mouse Chording & Macros"),
        )
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Hold Middle Click and click other buttons to trigger custom shortcuts (Teevolution Terra Pro compatible)."),
        )
        .into_any_element()
}

#[cfg(windows)]
fn render_status_lines(cx: &mut Context<AppView>) -> Option<AnyElement> {
    let mut column = div().flex().flex_col().gap_1();
    let mut has_content = false;

    if let Some(error) = last_error() {
        column = column.child(div().text_xs().text_color(cx.theme().danger).child(error));
        has_content = true;
    }
    if let Some((message, is_error)) = hook_status_line() {
        let color = if is_error {
            cx.theme().danger
        } else {
            cx.theme().muted_foreground
        };
        column = column.child(div().text_xs().text_color(color).child(message));
        has_content = true;
    }

    has_content.then(|| column.into_any_element())
}

#[cfg(windows)]
fn render_enable_row(enabled: bool, cx: &mut Context<AppView>) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .py_1()
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                        .child("Enable Chording Layer"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("When on, holding Middle Click lets you trigger macros using Right Click or Side Buttons."),
                ),
        )
        .child({
            let mut row = h_flex().gap_2();
            row = row.child(chord_chip(
                "chords-enabled-on".into(),
                "Active",
                enabled,
                cx,
                |_, cx| apply_change(cx, |c| c.enabled = true),
            ));
            row = row.child(chord_chip(
                "chords-enabled-off".into(),
                "Disabled",
                !enabled,
                cx,
                |_, cx| apply_change(cx, |c| c.enabled = false),
            ));
            row
        })
        .into_any_element()
}

#[cfg(windows)]
fn render_resume_row(resume_autoscroll: bool, cx: &mut Context<AppView>) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .py_1()
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                        .child("Resume autoscroll after a chord"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Move the mouse while still holding the wheel to keep scrolling."),
                ),
        )
        .child({
            let mut row = h_flex().gap_2();
            row = row.child(chord_chip(
                "chords-resume-on".into(),
                "On",
                resume_autoscroll,
                cx,
                |_, cx| apply_change(cx, |c| c.resume_autoscroll = true),
            ));
            row = row.child(chord_chip(
                "chords-resume-off".into(),
                "Off",
                !resume_autoscroll,
                cx,
                |_, cx| apply_change(cx, |c| c.resume_autoscroll = false),
            ));
            row
        })
        .into_any_element()
}

#[cfg(windows)]
fn render_deadzone_row(cfg: &ChordsConfig, cx: &mut Context<AppView>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .py_1()
        .child(render_deadzone_switch(cfg.deadzone_enabled, cx))
        .when(cfg.deadzone_enabled, |this| {
            this.child(render_deadzone_options(cfg, cx))
        })
        .into_any_element()
}

#[cfg(windows)]
fn render_deadzone_switch(enabled: bool, cx: &mut Context<AppView>) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                        .child("Chord only while holding still"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Move the mouse or roll the wheel while holding Middle Click and it acts like a normal hold-to-scroll."),
                ),
        )
        .child({
            let mut row = h_flex().gap_2();
            row = row.child(chord_chip(
                "chords-deadzone-on".into(),
                "On",
                enabled,
                cx,
                |_, cx| apply_change(cx, |c| c.deadzone_enabled = true),
            ));
            row = row.child(chord_chip(
                "chords-deadzone-off".into(),
                "Off",
                !enabled,
                cx,
                |_, cx| apply_change(cx, |c| c.deadzone_enabled = false),
            ));
            row
        })
        .into_any_element()
}

#[cfg(windows)]
fn render_deadzone_options(cfg: &ChordsConfig, cx: &mut Context<AppView>) -> AnyElement {
    let mut row = h_flex().gap_2().flex_wrap();
    for (label, radius) in [
        ("Small (24 px)", 24u32),
        ("Medium (40 px)", 40),
        ("Large (70 px)", 70),
    ] {
        row = row.child(chord_chip(
            format!("chords-deadzone-radius-{radius}"),
            label,
            cfg.deadzone_radius == radius,
            cx,
            move |_, cx| {
                apply_change(cx, move |c| c.deadzone_radius = radius);
                crate::chords_overlay::refresh_style(cx);
            },
        ));
    }
    row = row.child(chord_chip(
        "chords-deadzone-ring-show".into(),
        "Show ring",
        cfg.deadzone_ring,
        cx,
        |_, cx| {
            apply_change(cx, |c| c.deadzone_ring = true);
            crate::chords_overlay::refresh_style(cx);
        },
    ));
    row = row.child(chord_chip(
        "chords-deadzone-ring-hide".into(),
        "Hide ring",
        !cfg.deadzone_ring,
        cx,
        |_, cx| {
            apply_change(cx, |c| c.deadzone_ring = false);
            crate::chords_overlay::refresh_style(cx);
        },
    ));
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(row)
        .child(render_ring_opacity_row(cfg.ring_opacity, cx))
        .into_any_element()
}

#[cfg(windows)]
fn render_ring_opacity_row(opacity: u8, cx: &mut Context<AppView>) -> AnyElement {
    let mut row = h_flex().gap_2().flex_wrap().items_center();
    row = row.child(
        div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child("Ring opacity"),
    );
    for percent in [25u8, 40, 60, 100] {
        row = row.child(chord_chip(
            format!("chords-ring-opacity-{percent}"),
            match percent {
                25 => "25 %",
                40 => "40 %",
                60 => "60 %",
                _ => "100 %",
            },
            opacity == percent,
            cx,
            move |_, cx| {
                apply_change(cx, move |c| c.ring_opacity = percent);
                crate::chords_overlay::refresh_style(cx);
            },
        ));
    }
    row.into_any_element()
}

#[cfg(windows)]
fn render_overlay_block(cfg: &ChordsConfig, cx: &mut Context<AppView>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .py_2()
        .child(div().h(px(1.)).w_full().bg(cx.theme().border))
        .child(render_combo_heading(
            "Action pop-up",
            "A small card confirms each chord action.",
            cx,
        ))
        .child(render_overlay_toggle_row(cfg.overlay_enabled, cx))
        .child({
            let mut row = h_flex().gap_2().flex_wrap();
            row = row.child(chord_chip(
                "chords-overlay-move".into(),
                "Move overlay",
                false,
                cx,
                |_, cx| crate::chords_overlay::start_move_mode(cx),
            ));
            row = row.child(chord_chip(
                "chords-overlay-lock".into(),
                "Lock position",
                false,
                cx,
                |_, cx| crate::chords_overlay::lock_position(cx),
            ));
            row = row.child(chord_chip(
                "chords-overlay-reset".into(),
                "Reset position",
                false,
                cx,
                |_, cx| {
                    crate::chords_overlay::reset_position(cx);
                    cx.notify();
                },
            ));
            row
        })
        .child(render_osd_opacity_row(cfg.osd_opacity, cx))
        .into_any_element()
}

#[cfg(windows)]
fn render_osd_opacity_row(opacity: u8, cx: &mut Context<AppView>) -> AnyElement {
    let mut row = h_flex().gap_2().flex_wrap().items_center();
    row = row.child(
        div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child("Opacity"),
    );
    for percent in [40u8, 60, 85, 100] {
        row = row.child(chord_chip(
            format!("chords-osd-opacity-{percent}"),
            match percent {
                40 => "40 %",
                60 => "60 %",
                85 => "85 %",
                _ => "100 %",
            },
            opacity == percent,
            cx,
            move |_, cx| {
                apply_change(cx, move |c| c.osd_opacity = percent);
                crate::chords_overlay::refresh_style(cx);
            },
        ));
    }
    row.into_any_element()
}

#[cfg(windows)]
fn render_overlay_toggle_row(enabled: bool, cx: &mut Context<AppView>) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                        .child("Show action pop-up"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Appears briefly after each chord action."),
                ),
        )
        .child(render_overlay_toggle_chips(enabled, cx))
        .into_any_element()
}

#[cfg(windows)]
fn render_overlay_toggle_chips(enabled: bool, cx: &mut Context<AppView>) -> AnyElement {
    let mut row = h_flex().gap_2();
    row = row.child(chord_chip(
        "chords-overlay-shown".into(),
        "Shown",
        enabled,
        cx,
        |_, cx| {
            apply_change(cx, |c| c.overlay_enabled = true);
            crate::chords_overlay::refresh_style(cx);
        },
    ));
    row = row.child(chord_chip(
        "chords-overlay-hidden".into(),
        "Hidden",
        !enabled,
        cx,
        |_, cx| {
            apply_change(cx, |c| c.overlay_enabled = false);
            crate::chords_overlay::refresh_style(cx);
        },
    ));
    row.into_any_element()
}

#[cfg(windows)]
fn apply_change(cx: &mut Context<AppView>, f: impl FnOnce(&mut openmouse_chords::ChordsConfig)) {
    report_config_result(update_config(f));
    cx.notify();
}

#[cfg(windows)]
pub(crate) fn report_config_result(result: Result<(), openmouse_chords::ConfigError>) {
    let mut last_error = match LAST_ERROR.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    *last_error = match result {
        Ok(()) => None,
        Err(error) => Some(format!("Couldn't save chording settings: {error}")),
    };
}

#[cfg(windows)]
fn last_error() -> Option<String> {
    match LAST_ERROR.lock() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

#[cfg(windows)]
fn hook_status_line() -> Option<(String, bool)> {
    match hook_status() {
        HookStatus::NotStarted | HookStatus::Active => None,
        HookStatus::AlreadyRunning => Some((
            "Chording is handled by another running OpenMouse instance.".to_string(),
            false,
        )),
        HookStatus::Failed(error) => Some((format!("Chording could not start: {error}"), true)),
    }
}

#[cfg(windows)]
fn chord_chip(
    id: String,
    label: &'static str,
    selected: bool,
    cx: &mut Context<AppView>,
    on_click: impl Fn(&mut AppView, &mut Context<AppView>) + 'static,
) -> Stateful<Div> {
    let primary = cx.theme().primary;
    div()
        .id(SharedString::from(id))
        .cursor_pointer()
        .px_3()
        .py_1p5()
        .rounded_md()
        .border_1()
        .text_sm()
        .border_color(if selected { primary } else { cx.theme().border })
        .when(selected, |this| this.bg(Hsla { a: 0.14, ..primary }))
        .text_color(if selected {
            cx.theme().foreground
        } else {
            cx.theme().muted_foreground
        })
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)))
}

#[cfg(windows)]
fn render_combo_row(
    title: &'static str,
    description: &'static str,
    prefix: &'static str,
    current: ChordAction,
    cx: &mut Context<AppView>,
    on_select: impl Fn(ChordAction, &mut Context<AppView>) + Copy + 'static,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .py_2()
        .child(render_combo_heading(title, description, cx))
        .child(render_combo_chips(prefix, current, cx, on_select))
        .into_any_element()
}

#[cfg(windows)]
fn render_combo_heading(
    title: &'static str,
    description: &'static str,
    cx: &mut Context<AppView>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.theme().foreground)
                .child(title),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(description),
        )
        .into_any_element()
}

#[cfg(windows)]
fn render_combo_chips(
    prefix: &'static str,
    current: ChordAction,
    cx: &mut Context<AppView>,
    on_select: impl Fn(ChordAction, &mut Context<AppView>) + Copy + 'static,
) -> AnyElement {
    let mut row = h_flex().gap_2().flex_wrap();
    for action in ChordAction::ALL {
        let id = format!("{}-{}", prefix, action.label());
        row = row.child(chord_chip(
            id,
            action.label(),
            current == action,
            cx,
            move |_, cx| on_select(action, cx),
        ));
    }
    row.into_any_element()
}
