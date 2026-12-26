use crate::color::Rgba;
#[cfg(feature = "image")]
use crate::image::NativeImage;
use crate::retained::{
    BoxRenderable, BoxWidgetOptions, CodeOptions, CodeRenderable, DiffOptions, DiffRenderable,
    DiffView, FragmentRenderable, InputOptions, InputRenderable, ProgressBarColors,
    ProgressBarOptions, ProgressBarRenderable, ProgressBarStyle, ProgressBarThresholds, Renderable,
    RenderableOptions, ScrollBoxOptions, ScrollBoxRenderable, SelectOption, SelectRenderable,
    SelectRenderableOptions, TabSelectOption, TabSelectRenderable, TabSelectRenderableOptions,
    TextRenderable, TextTableContent, TextTableOptions, TextTableRenderable, TextareaOptions,
    TextareaRenderable,
};
#[cfg(feature = "image")]
use crate::retained::{
    ImageProtocol, ImageRenderable, ImageRenderableOptions, ImageRenderableSource,
};
#[cfg(feature = "markdown")]
use crate::retained::{MarkdownOptions, MarkdownRenderable};
use crate::text::TextChunk;

use super::types::{IncrementalNodeSpec, NodeId, NodeKindTag};

fn node_label(id: NodeId) -> String {
    format!("inc-{}", id.as_u64())
}

fn normalize_crlf(text: &str) -> String {
    if text.contains("\r\n") {
        text.replace("\r\n", "\n")
    } else {
        text.to_owned()
    }
}

fn build_table_content(rows: &[Vec<String>]) -> TextTableContent {
    rows.iter()
        .map(|row| {
            row.iter()
                .map(|cell| {
                    Some(vec![TextChunk {
                        text: normalize_crlf(cell),
                        fg: None,
                        bg: None,
                        attributes: None,
                        link: None,
                    }])
                })
                .collect()
        })
        .collect()
}

fn apply_common_options(
    renderable: &mut dyn Renderable,
    options: &RenderableOptions,
    buffered: bool,
) {
    renderable.set_position(options.left, options.top);
    renderable.set_width(options.width);
    renderable.set_height(options.height);
    renderable.set_z_index(options.z_index);
    renderable.set_visible(options.visible);
    renderable.set_opacity(options.opacity);
    renderable.set_buffered(buffered);
    let state = renderable.state_mut();
    state.fg = options.fg;
    state.bg = options.bg;
    state.bold = options.bold;
    state.italic = options.italic;
    state.underline = options.underline;
    state.strikethrough = options.strikethrough;
    state.dim = options.dim;
    state.blink = options.blink;
    renderable.mark_dirty();
}

fn compile_box(
    label: String,
    options: &RenderableOptions,
    box_options: &BoxWidgetOptions,
    buffered: bool,
) -> Box<dyn Renderable> {
    let mut opts = options.clone();
    let mut bopts = box_options.clone();
    let effective_bg = opts.bg.or(bopts.background_color);
    opts.bg = effective_bg;
    bopts.background_color = effective_bg;
    let mut widget = BoxRenderable::new(label, opts, bopts);
    widget.set_buffered(buffered);
    Box::new(widget)
}

fn compile_scroll_box(
    label: String,
    options: &RenderableOptions,
    scroll_options: &ScrollBoxOptions,
    scroll_top: u32,
    scroll_left: u32,
    buffered: bool,
) -> Box<dyn Renderable> {
    let mut widget = ScrollBoxRenderable::new(label, options.clone(), scroll_options.clone());
    widget.set_scroll_top(scroll_top);
    widget.set_scroll_left(scroll_left);
    widget.set_buffered(buffered);
    Box::new(widget)
}

struct SelectBuild<'a> {
    options: &'a RenderableOptions,
    items: &'a [SelectOption],
    selected_index: usize,
    show_description: bool,
    show_selection_indicator: bool,
    wrap_selection: bool,
    background_color: Rgba,
    text_color: Rgba,
    selected_background_color: Rgba,
    selected_text_color: Rgba,
    buffered: bool,
}

fn compile_select(label: String, spec: &SelectBuild<'_>) -> Box<dyn Renderable> {
    let mut opts = SelectRenderableOptions::new();
    let mut renderable_opts = spec.options.clone();
    renderable_opts.id = Some(label);
    opts.renderable = renderable_opts;
    opts.options = spec.items.to_vec();
    opts.selected_index = spec.selected_index;
    opts.show_description = spec.show_description;
    opts.show_selection_indicator = spec.show_selection_indicator;
    opts.wrap_selection = spec.wrap_selection;
    opts.background_color = spec.background_color;
    opts.text_color = spec.text_color;
    opts.selected_background_color = spec.selected_background_color;
    opts.selected_text_color = spec.selected_text_color;
    let mut widget = SelectRenderable::new(opts);
    widget.set_buffered(spec.buffered);
    Box::new(widget)
}

struct TabSelectBuild<'a> {
    options: &'a RenderableOptions,
    tabs: &'a [TabSelectOption],
    selected_index: usize,
    tab_width: u32,
    show_description: bool,
    show_underline: bool,
    wrap_selection: bool,
    background_color: Option<Rgba>,
    text_color: Option<Rgba>,
    selected_background_color: Option<Rgba>,
    selected_text_color: Option<Rgba>,
    buffered: bool,
}

fn compile_tab_select(label: String, spec: &TabSelectBuild<'_>) -> Box<dyn Renderable> {
    let mut opts = TabSelectRenderableOptions::new();
    let mut renderable_opts = spec.options.clone();
    renderable_opts.id = Some(label);
    opts.renderable = renderable_opts;
    opts.options = spec.tabs.to_vec();
    opts.tab_width = spec.tab_width;
    opts.show_description = spec.show_description;
    opts.show_underline = spec.show_underline;
    opts.wrap_selection = spec.wrap_selection;
    opts.background_color = spec.background_color;
    opts.text_color = spec.text_color;
    opts.selected_background_color = spec.selected_background_color;
    opts.selected_text_color = spec.selected_text_color;
    let mut widget = TabSelectRenderable::new(opts);
    if !spec.tabs.is_empty() {
        widget.set_selected_index(spec.selected_index.min(spec.tabs.len().saturating_sub(1)));
    }
    widget.set_buffered(spec.buffered);
    Box::new(widget)
}

struct ProgressBarBuild<'a> {
    fraction: f64,
    pace_fraction: Option<f64>,
    style: ProgressBarStyle,
    thresholds: ProgressBarThresholds,
    invert_thresholds: bool,
    colors: ProgressBarColors,
    options: &'a RenderableOptions,
    buffered: bool,
}

fn compile_progress_bar(label: String, spec: &ProgressBarBuild<'_>) -> Box<dyn Renderable> {
    let mut renderable_opts = spec.options.clone();
    renderable_opts.id = Some(label);
    let opts = ProgressBarOptions::new(spec.fraction)
        .with_renderable(renderable_opts)
        .with_pace_fraction(spec.pace_fraction)
        .with_style(spec.style)
        .with_thresholds(spec.thresholds)
        .with_invert_thresholds(spec.invert_thresholds)
        .with_colors(spec.colors);
    let mut widget = ProgressBarRenderable::new(opts);
    widget.set_buffered(spec.buffered);
    Box::new(widget)
}

fn compile_code(
    label: String,
    content: &str,
    filetype: Option<&str>,
    show_line_numbers: bool,
    first_line_number: usize,
    options: &RenderableOptions,
    buffered: bool,
) -> Box<dyn Renderable> {
    let opts = CodeOptions {
        content: normalize_crlf(content),
        filetype: filetype.map(str::to_owned),
        show_line_numbers,
        first_line_number,
        renderable: options.clone(),
        ..CodeOptions::default()
    };
    let mut widget = CodeRenderable::new(label, opts);
    widget.set_buffered(buffered);
    Box::new(widget)
}

fn compile_diff(
    label: String,
    diff: &str,
    view: DiffView,
    filetype: Option<&str>,
    show_line_numbers: bool,
    options: &RenderableOptions,
    buffered: bool,
) -> Box<dyn Renderable> {
    let opts = DiffOptions {
        diff: normalize_crlf(diff),
        view,
        filetype: filetype.map(str::to_owned),
        show_line_numbers,
        renderable: options.clone(),
        ..DiffOptions::default()
    };
    let mut widget = DiffRenderable::new(label, opts);
    widget.set_buffered(buffered);
    Box::new(widget)
}

fn compile_markdown(
    label: String,
    content: &str,
    streaming: bool,
    conceal: bool,
    options: &RenderableOptions,
    buffered: bool,
) -> Option<Box<dyn Renderable>> {
    #[cfg(feature = "markdown")]
    {
        let opts = MarkdownOptions {
            content: normalize_crlf(content),
            streaming,
            conceal,
            renderable: options.clone(),
            ..MarkdownOptions::default()
        };
        let mut widget = MarkdownRenderable::new(label, opts);
        widget.set_buffered(buffered);
        Some(Box::new(widget))
    }
    #[cfg(not(feature = "markdown"))]
    {
        let _ = (label, content, streaming, conceal, options, buffered);
        None
    }
}

fn compile_image(
    label: String,
    width_px: u32,
    height_px: u32,
    rgba: &[u8],
    options: &RenderableOptions,
    buffered: bool,
) -> Option<Box<dyn Renderable>> {
    #[cfg(feature = "image")]
    {
        let mut renderable_opts = options.clone();
        renderable_opts.id = Some(label);
        let source = NativeImage::from_rgba(rgba.to_vec(), width_px, height_px)
            .ok()
            .map(ImageRenderableSource::Image);
        let opts = ImageRenderableOptions {
            renderable: renderable_opts,
            source,
            protocol: ImageProtocol::Blocks,
            ..ImageRenderableOptions::default()
        };
        let mut widget = ImageRenderable::new(opts);
        widget.set_buffered(buffered);
        Some(Box::new(widget))
    }
    #[cfg(not(feature = "image"))]
    {
        let _ = (label, width_px, height_px, rgba, options, buffered);
        None
    }
}

pub(super) fn compile_node(id: NodeId, spec: &IncrementalNodeSpec) -> Option<Box<dyn Renderable>> {
    let label = node_label(id);
    match spec {
        IncrementalNodeSpec::Box {
            options,
            box_options,
            buffered,
        } => Some(compile_box(label, options, box_options, *buffered)),
        IncrementalNodeSpec::Text {
            content,
            options,
            buffered,
        } => {
            let mut widget = TextRenderable::new(label, normalize_crlf(content), options.clone());
            widget.set_buffered(*buffered);
            Some(Box::new(widget))
        }
        IncrementalNodeSpec::Fragment => Some(Box::new(FragmentRenderable::new(label))),
        IncrementalNodeSpec::ScrollBox {
            options,
            scroll_options,
            scroll_top,
            scroll_left,
            buffered,
        } => Some(compile_scroll_box(
            label,
            options,
            scroll_options,
            *scroll_top,
            *scroll_left,
            *buffered,
        )),
        IncrementalNodeSpec::Input {
            options,
            input_options,
            focused,
            buffered,
        } => {
            let mut widget = InputRenderable::new(label, options.clone(), input_options.clone());
            if *focused {
                widget.focus();
            }
            widget.set_buffered(*buffered);
            Some(Box::new(widget))
        }
        IncrementalNodeSpec::Textarea {
            options,
            textarea_options,
            focused,
            buffered,
        } => {
            let mut widget =
                TextareaRenderable::new(label, options.clone(), textarea_options.clone());
            if *focused {
                widget.focus();
            }
            widget.set_buffered(*buffered);
            Some(Box::new(widget))
        }
        IncrementalNodeSpec::Select {
            options,
            items,
            selected_index,
            show_description,
            show_selection_indicator,
            wrap_selection,
            background_color,
            text_color,
            selected_background_color,
            selected_text_color,
            buffered,
        } => Some(compile_select(
            label,
            &SelectBuild {
                options,
                items,
                selected_index: *selected_index,
                show_description: *show_description,
                show_selection_indicator: *show_selection_indicator,
                wrap_selection: *wrap_selection,
                background_color: *background_color,
                text_color: *text_color,
                selected_background_color: *selected_background_color,
                selected_text_color: *selected_text_color,
                buffered: *buffered,
            },
        )),
        IncrementalNodeSpec::TabSelect {
            options,
            tabs,
            selected_index,
            tab_width,
            show_description,
            show_underline,
            wrap_selection,
            background_color,
            text_color,
            selected_background_color,
            selected_text_color,
            buffered,
        } => Some(compile_tab_select(
            label,
            &TabSelectBuild {
                options,
                tabs,
                selected_index: *selected_index,
                tab_width: *tab_width,
                show_description: *show_description,
                show_underline: *show_underline,
                wrap_selection: *wrap_selection,
                background_color: *background_color,
                text_color: *text_color,
                selected_background_color: *selected_background_color,
                selected_text_color: *selected_text_color,
                buffered: *buffered,
            },
        )),
        IncrementalNodeSpec::Code {
            content,
            filetype,
            show_line_numbers,
            first_line_number,
            options,
            buffered,
        } => Some(compile_code(
            label,
            content,
            filetype.as_deref(),
            *show_line_numbers,
            *first_line_number,
            options,
            *buffered,
        )),
        IncrementalNodeSpec::Diff {
            diff,
            view,
            filetype,
            show_line_numbers,
            options,
            buffered,
        } => Some(compile_diff(
            label,
            diff,
            *view,
            filetype.as_deref(),
            *show_line_numbers,
            options,
            *buffered,
        )),
        IncrementalNodeSpec::Markdown {
            content,
            streaming,
            conceal,
            options,
            buffered,
        } => compile_markdown(label, content, *streaming, *conceal, options, *buffered),
        IncrementalNodeSpec::Image {
            width_px,
            height_px,
            rgba,
            options,
            buffered,
        } => compile_image(label, *width_px, *height_px, rgba, options, *buffered),
        IncrementalNodeSpec::TextTable {
            rows,
            border,
            show_borders,
            cell_padding,
            options,
            buffered,
        } => {
            let mut renderable_opts = options.clone();
            renderable_opts.id = Some(label);
            let mut opts = TextTableOptions::default()
                .with_renderable(renderable_opts)
                .with_content(build_table_content(rows));
            opts.border = *border;
            opts.show_borders = *show_borders;
            opts.cell_padding = *cell_padding;
            let mut widget = TextTableRenderable::new(opts);
            widget.set_buffered(*buffered);
            Some(Box::new(widget))
        }
        IncrementalNodeSpec::ProgressBar {
            fraction,
            pace_fraction,
            style,
            thresholds,
            invert_thresholds,
            colors,
            options,
            buffered,
        } => Some(compile_progress_bar(
            label,
            &ProgressBarBuild {
                fraction: *fraction,
                pace_fraction: *pace_fraction,
                style: *style,
                thresholds: *thresholds,
                invert_thresholds: *invert_thresholds,
                colors: *colors,
                options,
                buffered: *buffered,
            },
        )),
    }
}

pub(super) fn apply_text_in_place(node: &mut dyn Renderable, kind: NodeKindTag, text: &str) {
    let normalized = normalize_crlf(text);
    match kind {
        NodeKindTag::Text => {
            if let Some(widget) = node.downcast_mut::<TextRenderable>() {
                widget.set_content(normalized);
            }
        }
        NodeKindTag::Input => {
            if let Some(widget) = node.downcast_mut::<InputRenderable>() {
                widget.set_text(&normalized);
            }
        }
        NodeKindTag::Textarea => {
            if let Some(widget) = node.downcast_mut::<TextareaRenderable>() {
                widget.set_text(&normalized);
            }
        }
        NodeKindTag::Code => {
            if let Some(widget) = node.downcast_mut::<CodeRenderable>() {
                widget.set_content(normalized);
            }
        }
        NodeKindTag::Diff => {
            if let Some(widget) = node.downcast_mut::<DiffRenderable>() {
                widget.set_diff(normalized);
            }
        }
        NodeKindTag::Markdown =>
        {
            #[cfg(feature = "markdown")]
            if let Some(widget) = node.downcast_mut::<MarkdownRenderable>() {
                widget.set_content(normalized);
            }
        }
        NodeKindTag::Box
        | NodeKindTag::Fragment
        | NodeKindTag::ScrollBox
        | NodeKindTag::Select
        | NodeKindTag::TabSelect
        | NodeKindTag::Image
        | NodeKindTag::TextTable
        | NodeKindTag::ProgressBar => {}
    }
}

fn update_box_in_place(
    node: &mut dyn Renderable,
    options: &RenderableOptions,
    box_options: &BoxWidgetOptions,
    buffered: bool,
) {
    apply_common_options(node, options, buffered);
    if let Some(widget) = node.downcast_mut::<BoxRenderable>() {
        let effective_bg = options.bg.or(box_options.background_color);
        widget.set_background_color(effective_bg);
        widget.set_border(box_options.border);
        widget.set_border_color(box_options.border_color);
        if let Some(title) = &box_options.title {
            widget.set_title(title.clone());
        }
    }
}

fn update_scroll_in_place(
    node: &mut dyn Renderable,
    options: &RenderableOptions,
    scroll_options: &ScrollBoxOptions,
    scroll_top: u32,
    scroll_left: u32,
    buffered: bool,
) {
    apply_common_options(node, options, buffered);
    if let Some(widget) = node.downcast_mut::<ScrollBoxRenderable>() {
        widget.set_content_size(scroll_options.content_width, scroll_options.content_height);
        widget.set_background_color(scroll_options.background_color);
        widget.set_vertical_scrollbar(scroll_options.vertical_scrollbar);
        widget.set_horizontal_scrollbar(scroll_options.horizontal_scrollbar);
        widget.set_scrollbar_color(scroll_options.scrollbar_color);
        widget.set_scrollbar_track_color(scroll_options.scrollbar_track_color);
        widget.set_sticky_scroll(scroll_options.sticky_scroll);
        widget.set_scroll_top(scroll_top);
        widget.set_scroll_left(scroll_left);
    }
}

fn update_input_in_place(
    node: &mut dyn Renderable,
    options: &RenderableOptions,
    input_options: &InputOptions,
    focused: bool,
    buffered: bool,
) {
    apply_common_options(node, options, buffered);
    if let Some(widget) = node.downcast_mut::<InputRenderable>() {
        widget.set_text(&normalize_crlf(&input_options.value));
        if focused {
            widget.focus();
        } else {
            widget.blur();
        }
    }
}

fn update_textarea_in_place(
    node: &mut dyn Renderable,
    options: &RenderableOptions,
    textarea_options: &TextareaOptions,
    focused: bool,
    buffered: bool,
) {
    apply_common_options(node, options, buffered);
    if let Some(widget) = node.downcast_mut::<TextareaRenderable>() {
        widget.set_text(&normalize_crlf(&textarea_options.common.value));
        if focused {
            widget.focus();
        } else {
            widget.blur();
        }
    }
}

fn update_select_in_place(node: &mut dyn Renderable, spec: &SelectBuild<'_>) {
    apply_common_options(node, spec.options, spec.buffered);
    if let Some(widget) = node.downcast_mut::<SelectRenderable>() {
        widget.set_options(spec.items.to_vec());
        widget.set_selected_index(spec.selected_index);
        widget.set_show_description(spec.show_description);
        widget.set_show_selection_indicator(spec.show_selection_indicator);
        widget.set_wrap_selection(spec.wrap_selection);
    }
}

fn update_tab_select_in_place(node: &mut dyn Renderable, spec: &TabSelectBuild<'_>) {
    apply_common_options(node, spec.options, spec.buffered);
    if let Some(widget) = node.downcast_mut::<TabSelectRenderable>() {
        widget.set_options(spec.tabs.to_vec());
        if !spec.tabs.is_empty() {
            widget.set_selected_index(spec.selected_index.min(spec.tabs.len().saturating_sub(1)));
        }
        widget.set_tab_width(spec.tab_width);
        widget.set_show_description(spec.show_description);
        widget.set_show_underline(spec.show_underline);
    }
}

pub(super) fn apply_props_in_place(node: &mut dyn Renderable, spec: &IncrementalNodeSpec) {
    match spec {
        IncrementalNodeSpec::Box {
            options,
            box_options,
            buffered,
        } => update_box_in_place(node, options, box_options, *buffered),
        IncrementalNodeSpec::Text {
            content,
            options,
            buffered,
        } => {
            apply_common_options(node, options, *buffered);
            if let Some(widget) = node.downcast_mut::<TextRenderable>() {
                widget.set_content(normalize_crlf(content));
            }
        }
        IncrementalNodeSpec::Fragment => {}
        IncrementalNodeSpec::ScrollBox {
            options,
            scroll_options,
            scroll_top,
            scroll_left,
            buffered,
        } => update_scroll_in_place(
            node,
            options,
            scroll_options,
            *scroll_top,
            *scroll_left,
            *buffered,
        ),
        IncrementalNodeSpec::Input {
            options,
            input_options,
            focused,
            buffered,
        } => update_input_in_place(node, options, input_options, *focused, *buffered),
        IncrementalNodeSpec::Textarea {
            options,
            textarea_options,
            focused,
            buffered,
        } => update_textarea_in_place(node, options, textarea_options, *focused, *buffered),
        IncrementalNodeSpec::Select {
            options,
            items,
            selected_index,
            show_description,
            show_selection_indicator,
            wrap_selection,
            background_color,
            text_color,
            selected_background_color,
            selected_text_color,
            buffered,
        } => update_select_in_place(
            node,
            &SelectBuild {
                options,
                items,
                selected_index: *selected_index,
                show_description: *show_description,
                show_selection_indicator: *show_selection_indicator,
                wrap_selection: *wrap_selection,
                background_color: *background_color,
                text_color: *text_color,
                selected_background_color: *selected_background_color,
                selected_text_color: *selected_text_color,
                buffered: *buffered,
            },
        ),
        IncrementalNodeSpec::TabSelect {
            options,
            tabs,
            selected_index,
            tab_width,
            show_description,
            show_underline,
            wrap_selection,
            background_color,
            text_color,
            selected_background_color,
            selected_text_color,
            buffered,
        } => update_tab_select_in_place(
            node,
            &TabSelectBuild {
                options,
                tabs,
                selected_index: *selected_index,
                tab_width: *tab_width,
                show_description: *show_description,
                show_underline: *show_underline,
                wrap_selection: *wrap_selection,
                background_color: *background_color,
                text_color: *text_color,
                selected_background_color: *selected_background_color,
                selected_text_color: *selected_text_color,
                buffered: *buffered,
            },
        ),
        IncrementalNodeSpec::Code {
            content,
            filetype,
            show_line_numbers,
            first_line_number,
            options,
            buffered,
        } => {
            apply_common_options(node, options, *buffered);
            if let Some(widget) = node.downcast_mut::<CodeRenderable>() {
                widget.set_filetype(filetype.as_deref());
                widget.set_show_line_numbers(*show_line_numbers);
                widget.set_first_line_number(*first_line_number);
                widget.set_content(normalize_crlf(content));
            }
        }
        IncrementalNodeSpec::Diff {
            diff,
            view,
            filetype,
            show_line_numbers,
            options,
            buffered,
        } => {
            apply_common_options(node, options, *buffered);
            if let Some(widget) = node.downcast_mut::<DiffRenderable>() {
                widget.set_view(*view);
                widget.set_filetype(filetype.as_deref());
                widget.set_show_line_numbers(*show_line_numbers);
                widget.set_diff(normalize_crlf(diff));
            }
        }
        IncrementalNodeSpec::Markdown {
            content,
            streaming,
            options,
            buffered,
            ..
        } => {
            apply_common_options(node, options, *buffered);
            #[cfg(feature = "markdown")]
            if let Some(widget) = node.downcast_mut::<MarkdownRenderable>() {
                widget.set_streaming(*streaming);
                widget.set_content(normalize_crlf(content));
            }
            #[cfg(not(feature = "markdown"))]
            {
                let _ = (content, streaming);
            }
        }
        IncrementalNodeSpec::Image {
            width_px,
            height_px,
            rgba,
            options,
            buffered,
        } => {
            apply_common_options(node, options, *buffered);
            #[cfg(feature = "image")]
            if let Some(widget) = node.downcast_mut::<ImageRenderable>() {
                let source = NativeImage::from_rgba(rgba.clone(), *width_px, *height_px)
                    .ok()
                    .map(ImageRenderableSource::Image);
                widget.set_source(source);
            }
            #[cfg(not(feature = "image"))]
            {
                let _ = (width_px, height_px, rgba);
            }
        }
        IncrementalNodeSpec::TextTable {
            rows,
            border,
            show_borders,
            cell_padding,
            options,
            buffered,
        } => {
            apply_common_options(node, options, *buffered);
            if let Some(widget) = node.downcast_mut::<TextTableRenderable>() {
                widget.set_border(*border);
                widget.set_show_borders(*show_borders);
                widget.set_cell_padding(*cell_padding);
                widget.set_content(build_table_content(rows));
            }
        }
        IncrementalNodeSpec::ProgressBar {
            fraction,
            pace_fraction,
            options,
            buffered,
            ..
        } => {
            apply_common_options(node, options, *buffered);
            if let Some(widget) = node.downcast_mut::<ProgressBarRenderable>() {
                widget.set_fraction(*fraction);
                widget.set_pace_fraction(*pace_fraction);
            }
        }
    }
}
