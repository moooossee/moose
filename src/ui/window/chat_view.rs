use crate::i18n::{gettext, gettext_f, gettext_noop, ngettext_f};

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use gtk::{Align, Orientation, glib::DateTime};

use crate::{
    APPLICATION_ID,
    conversations::{Message, MessageRole, MessageStatus},
    error::MooseError,
};

use super::{
    markdown_live::LiveMarkdown,
    markdown_view,
    widgets::{composer_button, icon_button, string_list_factory},
};

mod bubble;

pub(super) struct Chat {
    pub(super) root: gtk::Box,
    pub(super) messages: gtk::Box,
    pub(super) messages_scrolled: gtk::ScrolledWindow,
    pub(super) scroll: super::chat_scroll::ChatScroll,
    pub(super) status_page: adw::StatusPage,
    pub(super) welcome: adw::Clamp,
    pub(super) message_stack: gtk::Stack,
    pub(super) entry: gtk::TextView,
    pub(super) model_picker: gtk::DropDown,
    pub(super) profile_label: gtk::Label,
    pub(super) chat_settings_button: gtk::Button,
    pub(super) send_button: gtk::Button,
    pub(super) stop_button: gtk::Button,
    pub(super) create_document_button: gtk::Button,
    pub(super) create_image_button: gtk::Button,
    pub(super) draft_label: gtk::Label,
    pub(super) context_usage: super::context_usage::Controls,
    pub(super) thinking_picker: gtk::DropDown,
    pub(super) attachments: super::attachments::Controls,
    pub(super) commands: super::composer_commands::Controls,
}

pub(super) struct StreamingMessage {
    content: LiveMarkdown,
    indicator: gtk::Box,
    spinner: gtk::Spinner,
    activity: gtk::Box,
    status: gtk::Label,
    reasoning: gtk::Expander,
    reasoning_text: gtk::TextBuffer,
    reasoning_length: Cell<usize>,
    tools: gtk::Expander,
    tools_buffer: gtk::TextBuffer,
    tools_text: RefCell<String>,
    tool_notice: gtk::Label,
    web_sources: gtk::Expander,
    web_sources_box: gtk::Box,
}

impl Drop for StreamingMessage {
    fn drop(&mut self) {
        self.spinner.stop();
        self.indicator.set_visible(false);
        self.content
            .widget()
            .update_state(&[gtk::accessible::State::Busy(false)]);
    }
}

pub(super) fn build() -> Chat {
    let root = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    let status_page = adw::StatusPage::builder()
        .icon_name(APPLICATION_ID)
        .title(gettext("No Conversation Selected"))
        .description(gettext("Choose a model and start a conversation."))
        .hexpand(true)
        .vexpand(true)
        .build();

    let empty_clamp = adw::Clamp::builder()
        .maximum_size(860)
        .tightening_threshold(560)
        .margin_start(16)
        .margin_end(16)
        .hexpand(true)
        .vexpand(true)
        .child(&status_page)
        .build();

    let messages = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .hexpand(true)
        .vexpand(false)
        .valign(Align::Start)
        .build();
    messages.add_css_class("moose-chat-column");

    let messages_clamp = adw::Clamp::builder()
        .maximum_size(1080)
        .tightening_threshold(800)
        .margin_start(16)
        .margin_end(16)
        .hexpand(true)
        .child(&messages)
        .build();

    let scrolled = gtk::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .overlay_scrolling(false)
        .child(&messages_clamp)
        .build();

    let scroll = super::chat_scroll::ChatScroll::new(&scrolled);

    let message_stack = gtk::Stack::builder().hexpand(true).vexpand(true).build();
    message_stack.add_named(&empty_clamp, Some("empty"));
    message_stack.add_named(&scrolled, Some("messages"));
    message_stack.set_visible_child_name("empty");

    let composer = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .hexpand(true)
        .build();
    composer.add_css_class("moose-composer");

    let composer_area = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .hexpand(true)
        .margin_top(8)
        .margin_bottom(12)
        .build();
    let commands = super::composer_commands::build();
    composer_area.append(&commands.menu);

    let entry_buffer = gtk::TextBuffer::new(None);
    let entry = gtk::TextView::builder()
        .buffer(&entry_buffer)
        .accepts_tab(false)
        .bottom_margin(10)
        .hexpand(true)
        .left_margin(18)
        .right_margin(18)
        .top_margin(16)
        .wrap_mode(gtk::WrapMode::WordChar)
        .build();
    entry.add_css_class("flat");
    entry.add_css_class("moose-composer-entry");

    let entry_scroll = gtk::ScrolledWindow::builder()
        .child(&entry)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .max_content_height(180)
        .min_content_height(56)
        .propagate_natural_height(true)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build();
    entry_scroll.add_css_class("moose-composer-input");

    let entry_placeholder = gtk::Label::builder()
        .can_target(false)
        .halign(Align::Fill)
        .label(gettext("Ask anything, or type / for tools"))
        .margin_end(18)
        .margin_start(18)
        .margin_top(16)
        .valign(Align::Start)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .build();
    entry_placeholder.add_css_class("dim-label");
    entry_placeholder.add_css_class("moose-composer-placeholder");

    let entry_overlay = gtk::Overlay::builder()
        .child(&entry_scroll)
        .hexpand(true)
        .build();
    entry_overlay.add_overlay(&entry_placeholder);
    entry_overlay.set_measure_overlay(&entry_placeholder, false);

    let stop_button = composer_button("media-playback-stop-symbolic", &gettext("Stop Response"));
    let send_button = composer_button("go-up-symbolic", &gettext("Send Message (Enter)"));
    send_button.set_focus_on_click(false);
    send_button.add_css_class("moose-send-button");
    stop_button.add_css_class("moose-stop-button");
    send_button.set_sensitive(false);
    stop_button.set_sensitive(false);
    send_button.set_valign(Align::Center);
    stop_button.set_valign(Align::Center);
    let attachments = super::attachments::build();
    let composer_actions = gtk::Box::new(Orientation::Horizontal, 8);
    composer_actions.add_css_class("moose-composer-actions");
    let action_stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(120)
        .valign(Align::Center)
        .build();
    action_stack.add_named(&send_button, Some("send"));
    action_stack.add_named(&stop_button, Some("stop"));
    let hint = gtk::Label::builder()
        .label(gettext("Enter to send · Shift+Enter for a new line"))
        .xalign(1.0)
        .width_chars(1)
        .margin_start(8)
        .margin_end(8)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    hint.add_css_class("moose-composer-hint");
    let feedback = gtk::Box::new(Orientation::Horizontal, 6);
    feedback.set_hexpand(true);
    feedback.append(&hint);
    feedback.append(&attachments.status);
    feedback.append(&attachments.cancel);
    let feedback_revealer = gtk::Revealer::builder()
        .child(&feedback)
        .hexpand(true)
        .valign(Align::Center)
        .transition_type(gtk::RevealerTransitionType::Crossfade)
        .transition_duration(120)
        .build();
    composer_actions.append(&attachments.button);
    let create_document_button = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("document-new-symbolic")
                .label(gettext("Create Document"))
                .can_shrink(true)
                .build(),
        )
        .valign(Align::Center)
        .tooltip_text(gettext("Create a document, spreadsheet, or presentation"))
        .build();
    create_document_button.add_css_class("flat");
    create_document_button.add_css_class("moose-create-document-button");
    composer_actions.append(&create_document_button);
    let create_image_button = icon_button("image-x-generic-symbolic", &gettext("Create Image"));
    composer_actions.append(&create_image_button);
    composer_actions.append(&feedback_revealer);
    composer_actions.append(&action_stack);
    let focus = gtk::EventControllerFocus::new();
    composer.add_controller(focus.clone());
    let weak_composer = composer.downgrade();
    let weak_entry = entry.downgrade();
    let weak_placeholder = entry_placeholder.downgrade();
    let weak_stop = stop_button.downgrade();
    let weak_previews = attachments.previews.downgrade();
    let weak_stack = action_stack.downgrade();
    let weak_hint = hint.downgrade();
    let weak_status = attachments.status.downgrade();
    let weak_revealer = feedback_revealer.downgrade();
    let weak_focus = focus.downgrade();
    let update_feedback = std::rc::Rc::new(move || {
        let (
            Some(composer),
            Some(entry),
            Some(placeholder),
            Some(stop),
            Some(previews),
            Some(stack),
            Some(hint),
            Some(status),
            Some(revealer),
            Some(focus),
        ) = (
            weak_composer.upgrade(),
            weak_entry.upgrade(),
            weak_placeholder.upgrade(),
            weak_stop.upgrade(),
            weak_previews.upgrade(),
            weak_stack.upgrade(),
            weak_hint.upgrade(),
            weak_status.upgrade(),
            weak_revealer.upgrade(),
            weak_focus.upgrade(),
        )
        else {
            return;
        };
        let running = stop.is_sensitive();
        let has_text = entry.buffer().char_count() > 0;
        if has_text {
            composer.add_css_class("has-text");
        } else {
            composer.remove_css_class("has-text");
        }
        placeholder.set_visible(!has_text);
        placeholder.set_label(&gettext(if previews.is_visible() {
            gettext_noop("Ask about your files…")
        } else if running {
            gettext_noop("Write your next message…")
        } else {
            gettext_noop("Ask anything, or type / for tools")
        }));
        if !running && stop.has_focus() {
            entry.grab_focus();
        }
        stack.set_visible_child_name(if running { "stop" } else { "send" });
        let text = gettext(if running {
            gettext_noop("Responding… You can keep writing")
        } else {
            gettext_noop("Enter to send · Shift+Enter for a new line")
        });
        hint.set_label(&text);
        hint.set_tooltip_text(Some(&text));
        hint.set_visible(!status.is_visible());
        revealer.set_reveal_child(status.is_visible() || running || focus.contains_focus());
    });
    let update = update_feedback.clone();
    entry_buffer.connect_changed(move |_| update());
    let update = update_feedback.clone();
    stop_button.connect_sensitive_notify(move |_| update());
    let update = update_feedback.clone();
    attachments
        .previews
        .connect_visible_notify(move |_| update());
    let update = update_feedback.clone();
    attachments.status.connect_visible_notify(move |_| update());
    let update = update_feedback.clone();
    focus.connect_contains_focus_notify(move |_| update());
    update_feedback();

    let model_picker = gtk::DropDown::from_strings(&[&gettext("No model selected")]);
    model_picker.set_tooltip_text(Some(&gettext("Active Model")));
    model_picker.set_sensitive(false);
    model_picker.set_halign(Align::Start);
    model_picker.set_valign(Align::Center);
    model_picker.set_hexpand(false);
    model_picker.set_expression(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        gtk::Expression::NONE,
        "string",
    )));
    model_picker.set_enable_search(true);
    model_picker.set_search_match_mode(gtk::StringFilterMatchMode::Substring);
    model_picker.set_factory(Some(&string_list_factory(22, false)));
    model_picker.set_list_factory(Some(&string_list_factory(44, true)));
    model_picker.add_css_class("flat");
    model_picker.add_css_class("moose-model-picker");

    let chat_settings_button =
        icon_button("preferences-system-symbolic", &gettext("Chat Settings"));
    chat_settings_button.add_css_class("moose-chat-settings-button");
    chat_settings_button.set_valign(Align::Center);
    chat_settings_button
        .update_property(&[gtk::accessible::Property::Label(&gettext("Chat Settings"))]);

    let profile_label = gtk::Label::new(None);
    profile_label.set_width_chars(1);
    profile_label.set_max_width_chars(14);
    profile_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    profile_label.add_css_class("moose-profile-badge");
    profile_label.set_visible(false);

    let thinking_picker = gtk::DropDown::from_strings(&[&gettext("Reasoning: Auto")]);
    thinking_picker.add_css_class("flat");
    thinking_picker.add_css_class("moose-reasoning-picker");
    thinking_picker.set_valign(Align::Center);
    thinking_picker.set_tooltip_text(Some(&gettext("Use the model’s default reasoning behavior")));
    thinking_picker.set_sensitive(false);
    thinking_picker.set_factory(Some(&string_list_factory(18, false)));
    thinking_picker.set_list_factory(Some(&string_list_factory(24, true)));

    let model_row = gtk::Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .halign(Align::Start)
        .build();
    model_row.add_css_class("moose-model-row");
    model_row.append(&model_picker);
    model_row.append(&thinking_picker);
    model_row.append(&attachments.capability);
    model_row.append(&profile_label);
    model_row.append(&chat_settings_button);

    let attachment_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_height(true)
        .max_content_height(88)
        .child(&attachments.previews)
        .build();
    let attachment_section = gtk::Box::new(Orientation::Vertical, 0);
    attachment_section.add_css_class("moose-attachment-section");
    attachment_section.append(&attachment_scroll);
    attachments
        .previews
        .bind_property("visible", &attachment_section, "visible")
        .sync_create()
        .build();
    composer.append(&attachment_section);
    composer.append(&commands.active);
    composer.append(&entry_overlay);
    composer.append(&composer_actions);
    composer_area.append(&composer);
    let draft_label = gtk::Label::builder()
        .xalign(1.0)
        .hexpand(true)
        .valign(Align::Center)
        .width_chars(1)
        .max_width_chars(14)
        .single_line_mode(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    draft_label.add_css_class("caption");
    draft_label.add_css_class("dim-label");
    let composer_footer = gtk::Box::new(Orientation::Horizontal, 8);
    composer_footer.add_css_class("moose-composer-footer");
    model_row.set_valign(Align::Center);
    composer_footer.append(&model_row);
    composer_footer.append(&draft_label);
    let context_usage = super::context_usage::build();
    composer_footer.append(&context_usage.button);
    composer_area.append(&composer_footer);

    let composer_clamp = adw::Clamp::builder()
        .maximum_size(1080)
        .tightening_threshold(800)
        .margin_start(16)
        .margin_end(16)
        .hexpand(true)
        .valign(Align::End)
        .child(&composer_area)
        .build();

    root.append(&message_stack);
    root.append(&composer_clamp);
    let welcome = super::chat_welcome::build(&entry, &attachments.previews, &attachments.button);
    super::chat_welcome::show(&status_page, &welcome);

    Chat {
        root,
        messages,
        messages_scrolled: scrolled,
        scroll,
        status_page,
        welcome,
        message_stack,
        entry,
        model_picker,
        profile_label,
        chat_settings_button,
        send_button,
        stop_button,
        create_document_button,
        create_image_button,
        draft_label,
        context_usage,
        thinking_picker,
        attachments,
        commands,
    }
}

pub(super) fn append_stored_message(messages: &gtk::Box, message: &Message) -> gtk::Box {
    let content = stored_message_content(message);
    append_message(
        messages,
        message_role_label(&message.role),
        &content,
        Some(&message.created_at),
    )
}

pub(super) fn append_image_message(messages: &gtk::Box, message: &Message) -> gtk::Box {
    let row = append_message(messages, "Assistant", "", Some(&message.created_at));
    if let Some(content) = row.last_child() {
        content.set_visible(false);
    }
    row
}

pub(super) fn reuse_message_content(row: &gtk::Box, next: &gtk::Box) -> bool {
    fn content(row: &gtk::Box) -> Option<gtk::Box> {
        let mut child = row.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if widget.has_css_class("moose-markdown-content") {
                return widget.downcast().ok();
            }
        }
        None
    }

    let (Some(content), Some(next_content)) = (content(row), content(next)) else {
        return false;
    };
    markdown_view::live_view::finish(&content, &next_content);
    content.set_visible(next_content.is_visible());
    content.update_state(&[gtk::accessible::State::Busy(false)]);
    let mut child = row.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if &widget != content.upcast_ref::<gtk::Widget>() {
            row.remove(&widget);
        }
    }
    let mut sibling = None;
    while let Some(widget) = next.first_child() {
        next.remove(&widget);
        let widget = if &widget == next_content.upcast_ref::<gtk::Widget>() {
            row.reorder_child_after(&content, sibling.as_ref());
            content.clone().upcast::<gtk::Widget>()
        } else {
            row.insert_child_after(&widget, sibling.as_ref());
            widget
        };
        sibling = Some(widget);
    }
    true
}

pub(super) fn append_message(
    messages: &gtk::Box,
    role: &str,
    content: &str,
    created_at: Option<&str>,
) -> gtk::Box {
    let is_user = role == "You";
    let text_alignment = if is_user { 1.0 } else { 0.0 };
    let justification = if is_user {
        gtk::Justification::Right
    } else {
        gtk::Justification::Left
    };
    let row = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .halign(Align::Fill)
        .hexpand(true)
        .vexpand(false)
        .valign(Align::Start)
        .build();
    let role_label = gtk::Label::builder()
        .label(message_header_label(&gettext(role), created_at))
        .height_request(24)
        .halign(Align::Fill)
        .width_chars(1)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .xalign(text_alignment)
        .justify(justification)
        .build();
    let content_view = markdown_view::render(content);

    row.add_css_class("moose-message");
    if is_user {
        row.add_css_class("moose-message-outgoing");
        role_label.add_css_class("moose-message-user");
    }
    role_label.add_css_class("caption-heading");
    role_label.add_css_class("dim-label");
    role_label.add_css_class("moose-message-meta");
    if is_user {
        role_label.set_height_request(-1);
        role_label.set_width_chars(-1);
        role_label.add_css_class("moose-message-user-meta");
        if content.trim().is_empty() {
            row.append(&role_label);
        } else {
            markdown_view::constrain_width(&content_view, 72);
            content_view.add_css_class("moose-message-user-content");
            let group = gtk::Box::new(Orientation::Vertical, 5);
            group.append(&role_label);
            group.append(&content_view);
            let bubble = bubble::new(&group);
            bubble.add_css_class("moose-message-user-bubble");
            row.append(&bubble);
        }
    } else {
        row.append(&role_label);
        row.append(&content_view);
    }
    messages.append(&row);
    row
}

pub(super) fn append_streaming_message(
    messages: &gtk::Box,
    created_at: Option<&str>,
) -> StreamingMessage {
    let row = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .halign(Align::Fill)
        .hexpand(true)
        .vexpand(false)
        .valign(Align::Start)
        .build();
    let role_label = gtk::Label::builder()
        .label(message_header_label(&gettext("Assistant"), created_at))
        .height_request(24)
        .hexpand(true)
        .halign(Align::Fill)
        .width_chars(1)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .xalign(0.0)
        .justify(gtk::Justification::Left)
        .build();
    let thinking_indicator = gtk::Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .hexpand(true)
        .halign(Align::Fill)
        .valign(Align::Center)
        .build();
    let spinner = gtk::Spinner::new();
    spinner.set_size_request(14, 14);
    spinner.set_halign(Align::Center);
    spinner.set_valign(Align::Center);
    spinner.set_visible(false);
    spinner.add_css_class("moose-thinking-spinner");
    let activity = gtk::Box::new(Orientation::Horizontal, 0);
    activity.add_css_class("moose-thinking-dot");
    activity.set_halign(Align::Center);
    activity.set_valign(Align::Center);
    activity.set_visible(false);
    let activity_slot = gtk::Overlay::builder()
        .child(&spinner)
        .width_request(14)
        .height_request(14)
        .halign(Align::Start)
        .valign(Align::Center)
        .build();
    activity_slot.add_overlay(&activity);

    let thinking_label = gtk::Label::builder()
        .label(gettext("Waiting for response…"))
        .halign(Align::Fill)
        .hexpand(true)
        .width_chars(1)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    thinking_label.add_css_class("moose-thinking-label");
    let (reasoning, reasoning_text) = reasoning_section();
    reasoning.set_visible(false);
    let (tools, tools_buffer) = reasoning_section();
    tools.set_label(Some(&gettext("Tools")));
    tools.set_widget_name("moose-tool-activity");
    tools.set_visible(false);
    let tool_notice = tool_notice_label("");
    tool_notice.set_visible(false);
    let (web_sources, web_sources_box) = web_sources_section();

    let content = LiveMarkdown::new();
    content.widget().set_visible(false);
    content
        .widget()
        .update_state(&[gtk::accessible::State::Busy(true)]);

    row.add_css_class("moose-message");
    role_label.add_css_class("caption-heading");
    role_label.add_css_class("dim-label");
    role_label.add_css_class("moose-message-meta");
    thinking_indicator.add_css_class("moose-thinking");
    thinking_indicator.append(&activity_slot);
    thinking_indicator.append(&thinking_label);
    row.append(&role_label);
    row.append(&thinking_indicator);
    row.append(&reasoning);
    row.append(&tools);
    row.append(&tool_notice);
    row.append(content.widget());
    row.append(&web_sources);
    messages.append(&row);

    StreamingMessage {
        content,
        indicator: thinking_indicator,
        spinner,
        activity,
        status: thinking_label,
        reasoning,
        reasoning_text,
        reasoning_length: Cell::new(0),
        tools,
        tools_buffer,
        tools_text: RefCell::new(String::new()),
        tool_notice,
        web_sources,
        web_sources_box,
    }
}

pub(super) fn update_streaming_message(
    message: &StreamingMessage,
    content: &str,
    reasoning: &str,
    elapsed: u64,
    reasoning_ms: i64,
    reasoning_active: bool,
    tool: Option<&str>,
) {
    let has_content = !content.is_empty();
    message.indicator.set_visible(true);
    let writing = has_content && !reasoning_active && tool.is_none();
    message.activity.set_visible(writing);
    let spinning = !writing && (elapsed > 0 || tool.is_some());
    message.spinner.set_visible(spinning);
    message.spinner.set_spinning(spinning);
    let phase = gettext(tool.unwrap_or(if writing {
        gettext_noop("Writing response")
    } else if !reasoning_active {
        gettext_noop("Waiting for response")
    } else {
        gettext_noop("Reasoning")
    }));
    let status = if !writing && elapsed >= 10 {
        format!("{phase} · {elapsed}s")
    } else {
        phase
    };
    if message.status.text().as_str() != status.as_str() {
        message.status.set_text(&status);
    }
    message.content.widget().set_visible(has_content);
    message.content.update(content);
    message.reasoning.set_visible(!reasoning.is_empty());
    message.reasoning.set_label(Some(&gettext_f(
        "Reasoning · {arg1}s",
        &[("arg1", &(reasoning_ms / 1000).to_string())],
    )));
    let previous_length = message.reasoning_length.replace(reasoning.len());
    if previous_length < reasoning.len() {
        message.reasoning_text.insert(
            &mut message.reasoning_text.end_iter(),
            &reasoning[previous_length..],
        );
    } else if previous_length > reasoning.len() {
        message.reasoning_text.set_text(reasoning);
    }
}

pub(super) fn finish_streaming_message(
    message: &StreamingMessage,
    content: &str,
    reasoning: &str,
    elapsed: u64,
    reasoning_ms: i64,
    tools: &[crate::tools::ToolExecution],
) {
    update_streaming_message(
        message,
        content,
        reasoning,
        elapsed,
        reasoning_ms,
        false,
        None,
    );
    message.content.finish(&crate::i18n::message_text(content));
    message.spinner.stop();
    message.indicator.set_visible(false);
    message
        .content
        .widget()
        .update_state(&[gtk::accessible::State::Busy(false)]);
    fill_web_sources(&message.web_sources, &message.web_sources_box, tools);
}

pub(super) fn update_tool_activity(
    message: &StreamingMessage,
    tools: &[crate::tools::ToolExecution],
    notice: &str,
) {
    let text = tool_activity_text(tools);
    if *message.tools_text.borrow() != text {
        message.tools_buffer.set_text(&text);
        *message.tools_text.borrow_mut() = text;
    }
    message.tools.set_visible(!tools.is_empty());
    message.tools.set_label(Some(&tool_activity_label(tools)));
    message.tool_notice.set_visible(!notice.is_empty());
    if message.tool_notice.text().as_str() != notice {
        message.tool_notice.set_text(notice);
    }
}

fn tool_activity_label(tools: &[crate::tools::ToolExecution]) -> String {
    if let Some(tool) = tools
        .iter()
        .find(|tool| tool.status == crate::tools::ToolStatus::Running)
    {
        gettext(tool.running_label())
    } else if tools
        .iter()
        .any(|tool| tool.status == crate::tools::ToolStatus::Failed)
    {
        gettext("Tools · Check results")
    } else if tools.len() > 1 {
        ngettext_f(
            "Tools · {count} action",
            "Tools · {count} actions",
            tools.len() as u32,
            &[("count", &tools.len().to_string())],
        )
    } else {
        tools
            .first()
            .map(|tool| gettext(tool.label()))
            .unwrap_or_else(|| gettext("Tools"))
    }
}

fn web_sources_section() -> (gtk::Expander, gtk::Box) {
    let content = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(8)
        .build();
    let expander = gtk::Expander::builder()
        .label(gettext("Web Sources"))
        .child(&content)
        .visible(false)
        .build();
    expander.set_widget_name("moose-web-sources");
    (expander, content)
}

fn fill_web_sources(
    expander: &gtk::Expander,
    content: &gtk::Box,
    tools: &[crate::tools::ToolExecution],
) {
    while let Some(child) = content.first_child() {
        content.remove(&child);
    }
    let sources = crate::tools::web::sources(tools);
    expander.set_visible(!sources.is_empty());
    expander.set_label(Some(&gettext_f(
        "Web Sources · {arg1}",
        &[("arg1", &(sources.len()).to_string())],
    )));
    for source in sources {
        let row = gtk::Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .build();
        let link =
            gtk::LinkButton::with_label(&source.url, &format!("[{}] {}", source.id, source.title));
        link.set_halign(Align::Start);
        link.set_tooltip_text(Some(&source.url));
        if let Some(label) = link.child().and_downcast::<gtk::Label>() {
            label.set_wrap(true);
            label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            label.set_xalign(0.0);
            label.set_max_width_chars(64);
        }
        let domain = url::Url::parse(&source.url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
            .unwrap_or_default();
        let state = gettext(if source.page_read {
            if source.truncated {
                gettext_noop("Page read · excerpt")
            } else {
                gettext_noop("Page read")
            }
        } else {
            gettext_noop("Search snippet")
        });
        let meta = gtk::Label::builder()
            .label(format!("{domain} · {state}"))
            .xalign(0.0)
            .wrap(true)
            .selectable(true)
            .build();
        meta.set_tooltip_text(Some(&gettext_f(
            "Retrieved {arg1}",
            &[("arg1", &(source.retrieved_at).to_string())],
        )));
        meta.add_css_class("dim-label");
        meta.add_css_class("caption");
        row.append(&link);
        row.append(&meta);
        if !source.content.is_empty() {
            let (excerpt, buffer) = reasoning_section();
            excerpt.set_label(Some(&gettext("View source text")));
            buffer.set_text(&source.content);
            row.append(&excerpt);
        }
        content.append(&row);
    }
}

fn tool_activity_text(tools: &[crate::tools::ToolExecution]) -> String {
    tools
        .iter()
        .map(crate::tools::ToolExecution::summary)
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn tool_notice_label(notice: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(notice)
        .width_chars(1)
        .hexpand(true)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    label.add_css_class("caption");
    label.add_css_class("dim-label");
    label
}

fn reasoning_section() -> (gtk::Expander, gtk::TextBuffer) {
    let buffer = gtk::TextBuffer::new(None);
    let view = gtk::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(12)
        .right_margin(12)
        .top_margin(10)
        .bottom_margin(10)
        .build();
    view.add_css_class("moose-reasoning-text");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&view)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(64)
        .max_content_height(240)
        .propagate_natural_height(true)
        .build();
    let expander = gtk::Expander::builder()
        .label(gettext("Reasoning"))
        .child(&scroll)
        .expanded(false)
        .build();
    expander.add_css_class("moose-reasoning");
    expander.set_widget_name("moose-reasoning-details");
    (expander, buffer)
}

pub(super) fn append_details(row: &gtk::Box, details: &crate::storage::MessageDetails) {
    if details.tools.iter().any(|tool| !tool.sources.is_empty()) {
        let (expander, content) = web_sources_section();
        fill_web_sources(&expander, &content, &details.tools);
        row.append(&expander);
    }
    if !details.tools.is_empty() {
        let (expander, buffer) = reasoning_section();
        expander.set_label(Some(&tool_activity_label(&details.tools)));
        expander.set_widget_name("moose-tool-activity");
        buffer.set_text(&tool_activity_text(&details.tools));
        row.insert_child_after(&expander, row.first_child().as_ref());
    }
    if !details.tool_notice.is_empty() {
        row.append(&tool_notice_label(&details.tool_notice));
    }
    if !details.reasoning.is_empty() {
        let (expander, buffer) = reasoning_section();
        buffer.set_text(&details.reasoning);
        expander.set_label(Some(&gettext_f(
            "Reasoning · {arg1}s",
            &[("arg1", &(details.reasoning_ms / 1000).to_string())],
        )));
        row.insert_child_after(&expander, row.first_child().as_ref());
    }
}

pub(super) fn append_response_footer(row: &gtk::Box, model: &str, elapsed_seconds: Option<i64>) {
    let mut text = model.to_owned();
    if let Some(seconds) = elapsed_seconds {
        if !text.is_empty() {
            text.push_str(" · ");
        }
        text.push_str(&gettext_f(
            "{duration}s",
            &[("duration", &seconds.to_string())],
        ));
    }
    if text.is_empty() {
        return;
    }
    let label = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(["caption", "dim-label"])
        .build();
    row.append(&label);
}

pub(super) fn set_empty_state(status_page: &adw::StatusPage, title: &str, description: &str) {
    status_page.remove_css_class("compact");
    status_page.remove_css_class("moose-chat-welcome");
    status_page.set_title(title);
    status_page.set_description(Some(description));
}

fn message_header_label(role: &str, created_at: Option<&str>) -> String {
    created_at
        .map(format_message_timestamp)
        .filter(|timestamp| !timestamp.is_empty())
        .map(|timestamp| format!("{role} - {timestamp}"))
        .unwrap_or_else(|| role.to_string())
}

fn format_message_timestamp(value: &str) -> String {
    DateTime::from_iso8601(value, None)
        .and_then(|timestamp| timestamp.to_local())
        .map(|timestamp| format_message_datetime(&timestamp))
        .unwrap_or_else(|_| value.to_string())
}

fn format_message_datetime(timestamp: &DateTime) -> String {
    timestamp
        .format(&gettext("%B %-d, %-I:%M %p"))
        .or_else(|_| timestamp.format("%B %-d, %-I:%M %p"))
        .map(|value| value.to_string())
        .unwrap_or_default()
}

fn message_role_label(role: &MessageRole) -> &'static str {
    match role {
        MessageRole::System => gettext_noop("System"),
        MessageRole::User => gettext_noop("You"),
        MessageRole::Assistant => gettext_noop("Assistant"),
        MessageRole::Tool => gettext_noop("Tool"),
    }
}

fn stored_message_content(message: &Message) -> String {
    match message.status {
        MessageStatus::Streaming if message.content.trim().is_empty() => {
            gettext("Generating response...")
        }
        MessageStatus::Cancelled => {
            message_content_with_state(message, &gettext("Generation cancelled"))
        }
        MessageStatus::Incomplete => {
            message_content_with_state(message, &MooseError::ResponseLimit.to_string())
        }
        MessageStatus::Failed => message_content_with_state(message, &gettext("Generation failed")),
        _ => crate::i18n::message_text(&message.content),
    }
}

fn message_content_with_state(message: &Message, state: &str) -> String {
    if message.content.trim().is_empty() {
        state.to_string()
    } else {
        format!("{}\n\n{state}", message.content)
    }
}
