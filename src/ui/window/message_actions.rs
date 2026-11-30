use crate::i18n::{gettext, gettext_f, gettext_noop};

use std::{rc::Rc, time::Duration};

use adw::prelude::*;
use gtk::{Align, Orientation, gio, glib};

use crate::{
    attachments::Asset,
    conversations::{Message, MessageRole, MessageStatus},
    error::{MooseError, Result},
};

pub(super) use crate::chat::ChatSubmission as Submission;

use super::{
    Backend, WindowUi, chat_view, conversation_list, load_conversation, submit_message, widgets,
};

pub(super) fn bind(ui: &Rc<WindowUi>, backend: &Rc<Backend>) {
    for name in ["edit", "regenerate", "continue", "version", "fork"] {
        let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
        let weak_ui = Rc::downgrade(ui);
        let weak_backend = Rc::downgrade(backend);
        action.connect_activate(move |_, parameter| {
            let (Some(ui), Some(backend), Some(id)) = (
                weak_ui.upgrade(),
                weak_backend.upgrade(),
                parameter.and_then(|value| value.str()),
            ) else {
                return;
            };
            if backend.has_generation() {
                return;
            }
            let result = match name {
                "edit" => edit_inline(&ui, &backend, id),
                "regenerate" => {
                    submit_message(&ui, &backend, Submission::Regenerate(id.to_string()));
                    Ok(())
                }
                "continue" => {
                    submit_message(&ui, &backend, Submission::Continue(id.to_string()));
                    Ok(())
                }
                "version" => select_version(&ui, &backend, id),
                _ => fork(&ui, &backend, id),
            };
            if let Err(error) = result {
                ui.toast_overlay.add_toast(adw::Toast::new(&gettext_f(
                    "Message action could not be completed: {error}",
                    &[("error", &(error).to_string())],
                )));
            }
        });
        ui.message_action_group.add_action(&action);
    }
    ui.window
        .insert_action_group("message", Some(&ui.message_action_group));
}

pub(super) fn set_enabled(ui: &WindowUi, enabled: bool) {
    for name in ["edit", "regenerate", "continue", "version", "fork"] {
        if let Some(action) = ui
            .message_action_group
            .lookup_action(name)
            .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
        {
            action.set_enabled(enabled);
        }
    }
}

pub(super) fn render(ui: &WindowUi, backend: &Backend, skip: Option<&str>) -> Result<()> {
    let Some(id) = backend.active_conversation_id.borrow().clone() else {
        return Ok(());
    };
    let messages = backend.conversation_repository.list_messages(&id)?;
    let groups = backend.conversation_repository.message_versions(&id)?;
    let versions = groups
        .iter()
        .flat_map(|ids| ids.iter().map(move |id| (id.as_str(), ids)))
        .collect::<std::collections::HashMap<_, _>>();
    if gtk::prelude::GtkWindowExt::focus(&ui.window)
        .is_none_or(|focus| focus.is_ancestor(&ui.messages))
    {
        ui.entry.grab_focus();
    }
    let mut expanded = std::collections::HashSet::new();
    let mut row = ui.messages.first_child();
    while let Some(message_row) = row {
        let mut child = message_row.first_child();
        while let Some(widget) = child {
            if let Ok(expander) = widget.clone().downcast::<gtk::Expander>()
                && expander.is_expanded()
            {
                expanded.insert((
                    message_row.widget_name().to_string(),
                    expander.widget_name(),
                ));
            }
            child = widget.next_sibling();
        }
        row = message_row.next_sibling();
    }
    ui.streaming_message.borrow_mut().take();
    while let Some(child) = ui.messages.first_child() {
        ui.messages.remove(&child);
    }
    for message in messages
        .iter()
        .filter(|message| Some(message.id.as_str()) != skip)
    {
        if backend.active_generation.borrow().is_some()
            && backend.active_assistant_message_id.borrow().as_deref() == Some(message.id.as_str())
        {
            super::generation::append_live(ui, backend, message);
            continue;
        }
        let row = append_row(
            ui,
            backend,
            message,
            versions.get(message.id.as_str()).copied(),
        )?;
        let mut child = row.first_child();
        while let Some(widget) = child {
            if let Ok(expander) = widget.clone().downcast::<gtk::Expander>() {
                expander
                    .set_expanded(expanded.contains(&(message.id.clone(), expander.widget_name())));
            }
            child = widget.next_sibling();
        }
    }
    Ok(())
}

pub(super) fn refresh(ui: &WindowUi, backend: &Backend) {
    let should_scroll = ui.messages_scroll.is_following();
    if let Err(error) = render(ui, backend, None) {
        ui.toast_overlay.add_toast(adw::Toast::new(&gettext_f(
            "Conversation could not be displayed: {error}",
            &[("error", &(error).to_string())],
        )));
    }
    if should_scroll {
        ui.messages_scroll.follow();
    }
}

fn append_row(
    ui: &WindowUi,
    backend: &Backend,
    message: &Message,
    versions: Option<&Vec<String>>,
) -> Result<gtk::Box> {
    let details = backend
        .conversation_repository
        .message_details(&message.id)?;
    let request = backend.conversation_repository.image_request(&message.id)?;
    let image_response = if message.role == MessageRole::User {
        backend
            .conversation_repository
            .image_response_id(&message.id)?
    } else {
        None
    };
    let row = if request.is_some() {
        chat_view::append_image_message(&ui.messages, message)
    } else {
        chat_view::append_stored_message(&ui.messages, message)
    };
    if let Some(details) = &details {
        chat_view::append_details(&row, details);
    }
    let assets = super::attachments::append_stored(ui, backend, &row, &message.id)?;
    if let Some(response) = image_response.as_deref()
        && let Some(reference) = backend.conversation_repository.image_request(response)?
        && let Some(id) = reference.source_id.as_deref()
    {
        let source = backend.conversation_repository.asset(id)?;
        super::attachments::append_message_assets(ui, backend, &row, &[source]);
    }
    if let Some(request) = request.as_ref() {
        super::local_images::append_job_status(backend, &row, message, request);
    } else {
        super::document_creation::append(backend, &row, message)?;
    }
    if message.status.is_finished() {
        if let Some(request) = request.as_ref() {
            chat_view::append_response_footer(
                &row,
                &request.model_name,
                recorded_duration(message),
            );
        } else if let Some(details) = details {
            chat_view::append_response_footer(
                &row,
                &details.model,
                Some(details.elapsed_ms / 1000),
            );
        }
    }
    append_toolbar(
        &row,
        message,
        versions,
        request.as_ref().map(|_| assets.as_slice()),
        image_response.as_deref(),
    );
    row.set_widget_name(&message.id);
    Ok(row)
}

fn recorded_duration(message: &Message) -> Option<i64> {
    let completed = glib::DateTime::from_iso8601(message.completed_at.as_deref()?, None).ok()?;
    let created = glib::DateTime::from_iso8601(&message.created_at, None).ok()?;
    Some(completed.difference(&created).as_seconds().max(0))
}

pub(super) fn refresh_message(ui: &WindowUi, backend: &Backend, id: &str) {
    let should_scroll = ui.messages_scroll.is_following();
    let result = (|| -> Result<()> {
        let message = backend
            .conversation_repository
            .get_message(id)?
            .ok_or(MooseError::MessageNotFound)?;
        if backend.active_conversation_id.borrow().as_deref()
            != Some(message.conversation_id.as_str())
        {
            return Ok(());
        }
        let mut child = ui.messages.first_child();
        let mut previous = None;
        while let Some(row) = child {
            child = row.next_sibling();
            if row.widget_name() == id {
                previous = Some(row);
                break;
            }
        }
        let Some(previous) = previous else {
            return render(ui, backend, None);
        };
        let mut expanded = std::collections::HashSet::new();
        let mut child = previous.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if let Some(expander) = widget.downcast_ref::<gtk::Expander>()
                && expander.is_expanded()
            {
                expanded.insert(expander.widget_name());
            }
        }
        let versions = backend
            .conversation_repository
            .message_versions(&message.conversation_id)?;
        let group = versions
            .iter()
            .find(|group| group.iter().any(|version| version == id));
        let row = append_row(ui, backend, &message, group)?;
        if !expanded.is_empty() {
            let mut child = row.first_child();
            while let Some(widget) = child {
                child = widget.next_sibling();
                if let Some(expander) = widget.downcast_ref::<gtk::Expander>()
                    && expanded.contains(&expander.widget_name())
                {
                    expander.set_expanded(true);
                }
            }
        }
        let focus = gtk::prelude::GtkWindowExt::focus(&ui.window)
            .filter(|focus| focus.is_ancestor(&previous));
        if message.role == MessageRole::Assistant
            && message.status.is_finished()
            && let Some(previous_row) = previous.downcast_ref::<gtk::Box>()
            && chat_view::reuse_message_content(previous_row, &row)
        {
            ui.messages.remove(&row);
            if let Some(focus) = focus {
                if focus.is_ancestor(&previous) {
                    focus.grab_focus();
                } else {
                    ui.entry.grab_focus();
                }
            }
            return Ok(());
        }
        if gtk::prelude::GtkWindowExt::focus(&ui.window)
            .is_some_and(|focus| focus.is_ancestor(&previous))
        {
            ui.entry.grab_focus();
        }
        let sibling = previous.prev_sibling();
        ui.messages.remove(&row);
        ui.messages.insert_child_after(&row, sibling.as_ref());
        ui.messages.remove(&previous);
        Ok(())
    })();
    if let Err(error) = result {
        ui.toast_overlay.add_toast(adw::Toast::new(&gettext_f(
            "Message could not be displayed: {error}",
            &[("error", &(error).to_string())],
        )));
    }
    if should_scroll {
        ui.messages_scroll.follow();
    }
}

fn append_toolbar(
    row: &gtk::Box,
    message: &Message,
    versions: Option<&Vec<String>>,
    image_assets: Option<&[Asset]>,
    image_response: Option<&str>,
) {
    if image_assets.is_some() && !message.status.is_finished() {
        return;
    }
    let toolbar = gtk::Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .halign(if message.role == MessageRole::User {
            Align::End
        } else {
            Align::Start
        })
        .build();
    toolbar.add_css_class("moose-message-actions");
    if let Some(assets) = image_assets {
        append_image_actions(&toolbar, message, assets);
    } else {
        toolbar.append(&copy_button(message));
    }
    if message.role == MessageRole::User {
        toolbar.append(&action_button(
            "document-edit-symbolic",
            &gettext("Edit Message"),
            if image_response.is_some() {
                "edit-image-prompt"
            } else {
                "edit"
            },
            image_response.unwrap_or(&message.id),
        ));
    } else if message.role == MessageRole::Assistant
        && message.status.is_finished()
        && image_assets.is_none()
    {
        if message.status == MessageStatus::Complete && !message.content.trim().is_empty() {
            toolbar.append(&action_button(
                "document-new-symbolic",
                &gettext("Create Document from Response"),
                "create-document",
                &message.id,
            ));
        }
        let retry = matches!(
            message.status,
            MessageStatus::Incomplete | MessageStatus::Failed | MessageStatus::Cancelled
        );
        let button = action_button(
            "view-refresh-symbolic",
            &gettext(if retry {
                gettext_noop("Retry Response")
            } else {
                gettext_noop("Regenerate Response")
            }),
            "regenerate",
            &message.id,
        );
        if retry {
            button.set_child(Some(
                &adw::ButtonContent::builder()
                    .icon_name("view-refresh-symbolic")
                    .label(gettext("Retry"))
                    .build(),
            ));
        }
        toolbar.append(&button);
        if message.status == MessageStatus::Incomplete && !message.content.trim().is_empty() {
            let button = action_button(
                "media-playback-start-symbolic",
                &gettext("Continue Response"),
                "continue",
                &message.id,
            );
            button.set_child(Some(
                &adw::ButtonContent::builder()
                    .icon_name("media-playback-start-symbolic")
                    .label(gettext("Continue"))
                    .build(),
            ));
            toolbar.append(&button);
        }
    }
    if let Some(versions) = versions
        && let Some(index) = versions.iter().position(|id| *id == message.id)
    {
        let previous = action_button(
            "go-previous-symbolic",
            &gettext("Previous Version"),
            "version",
            &versions[index.saturating_sub(1)],
        );
        if index == 0 {
            previous.set_action_name(None);
        }
        previous.set_sensitive(index > 0);
        let next = action_button(
            "go-next-symbolic",
            &gettext("Next Version"),
            "version",
            &versions[(index + 1).min(versions.len() - 1)],
        );
        if index + 1 == versions.len() {
            next.set_action_name(None);
        }
        next.set_sensitive(index + 1 < versions.len());
        let label = gtk::Label::new(Some(&format!("{} / {}", index + 1, versions.len())));
        label.add_css_class("caption");
        label.set_tooltip_text(Some(&gettext(
            "Switch versions to restore their conversation",
        )));
        toolbar.append(&previous);
        toolbar.append(&label);
        toolbar.append(&next);
    }
    let menu = gio::Menu::new();
    if let Some(asset) =
        image_assets.and_then(|assets| assets.iter().find(|asset| asset.kind == "image"))
    {
        let item = gio::MenuItem::new(Some(&gettext("Increase Resolution…")), None);
        item.set_action_and_target_value(
            Some("message.upscale-image"),
            Some(&asset.id.to_variant()),
        );
        menu.append_item(&item);
    }
    if image_assets.is_none()
        && message.role == MessageRole::Assistant
        && message.status.is_finished()
        && message.status != MessageStatus::Incomplete
        && !message.content.trim().is_empty()
    {
        let item = gio::MenuItem::new(Some(&gettext("Continue Response")), None);
        item.set_action_and_target_value(Some("message.continue"), Some(&message.id.to_variant()));
        menu.append_item(&item);
    }
    let item = gio::MenuItem::new(Some(&gettext("Continue in New Chat")), None);
    item.set_action_and_target_value(Some("message.fork"), Some(&message.id.to_variant()));
    menu.append_item(&item);
    let more = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text(gettext("More Message Actions"))
        .menu_model(&menu)
        .build();
    more.add_css_class("flat");
    toolbar.append(&more);
    row.append(&toolbar);
}

fn copy_button(message: &Message) -> gtk::Button {
    let copy = widgets::icon_button("edit-copy-symbolic", &gettext("Copy Message"));
    copy.set_sensitive(!message.content.is_empty());
    let content = message.content.clone();
    copy.connect_clicked(move |button| {
        button.clipboard().set_text(&content);
        button.set_icon_name("object-select-symbolic");
        button.set_tooltip_text(Some(&gettext("Copied")));
        let weak = button.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(1600), move || {
            if let Some(button) = weak.upgrade() {
                button.set_icon_name("edit-copy-symbolic");
                button.set_tooltip_text(Some(&gettext("Copy Message")));
            }
        });
    });
    copy
}

fn append_image_actions(toolbar: &gtk::Box, message: &Message, assets: &[Asset]) {
    for asset in assets.iter().filter(|asset| asset.kind == "image") {
        toolbar.append(&action_button(
            "document-save-symbolic",
            &gettext("Save Image…"),
            "save-image",
            &asset.id,
        ));
    }
    let retry = message.status != MessageStatus::Complete;
    let button = action_button(
        "view-refresh-symbolic",
        &gettext(if retry {
            gettext_noop("Retry Image")
        } else {
            gettext_noop("Generate Again")
        }),
        "regenerate-image",
        &message.id,
    );
    if retry {
        button.set_child(Some(
            &adw::ButtonContent::builder()
                .icon_name("view-refresh-symbolic")
                .label(gettext("Retry"))
                .build(),
        ));
    }
    toolbar.append(&button);
}

pub(super) fn edit_image_button(id: &str) -> gtk::Button {
    let label = gettext("Edit with AI");
    let button = action_button("document-edit-symbolic", &label, "edit-image", id);
    button.remove_css_class("flat");
    button.add_css_class("osd");
    button.add_css_class("circular");
    button.add_css_class("moose-image-edit-button");
    button.update_property(&[gtk::accessible::Property::Label(&label)]);
    button
}

fn action_button(icon: &str, tooltip: &str, action: &str, id: &str) -> gtk::Button {
    let button = widgets::icon_button(icon, tooltip);
    button.set_action_target_value(Some(&id.to_variant()));
    button.set_action_name(Some(&format!("message.{action}")));
    button
}

fn current_message(ui_backend: &Backend, id: &str) -> Result<Message> {
    let conversation_id = ui_backend
        .active_conversation_id
        .borrow()
        .clone()
        .ok_or(MooseError::ConversationNotFound)?;
    ui_backend
        .conversation_repository
        .list_messages(&conversation_id)?
        .into_iter()
        .find(|message| message.id == id)
        .ok_or(MooseError::MessageNotFound)
}

fn select_version(ui: &Rc<WindowUi>, backend: &Rc<Backend>, id: &str) -> Result<()> {
    let message = backend
        .conversation_repository
        .get_message(id)?
        .ok_or(MooseError::MessageNotFound)?;
    if backend.active_conversation_id.borrow().as_deref() != Some(&message.conversation_id) {
        return Err(MooseError::MessageNotFound);
    }
    let focused_action =
        gtk::prelude::GtkWindowExt::focus(&ui.window).and_then(|focus| focus.tooltip_text());
    let position = ui.messages_scrolled.vadjustment().value();
    backend.conversation_repository.select_message_version(id)?;
    ui.messages_scroll.pause();
    render(ui, backend, None)?;
    conversation_list::refresh(ui, backend);
    if let Some(tooltip) = focused_action {
        let mut child = ui.messages.first_child();
        while let Some(row) = child {
            if row.widget_name() == id {
                if let Some(toolbar) = row.last_child() {
                    let mut control = toolbar.first_child();
                    while let Some(button) = control {
                        if button.tooltip_text().as_deref() == Some(tooltip.as_str())
                            && button.is_sensitive()
                        {
                            button.grab_focus();
                            break;
                        }
                        control = button.next_sibling();
                    }
                }
                break;
            }
            child = row.next_sibling();
        }
    }
    let adjustment = ui.messages_scrolled.vadjustment();
    glib::idle_add_local_once(move || {
        adjustment.set_value(position.min((adjustment.upper() - adjustment.page_size()).max(0.0)))
    });
    Ok(())
}

fn fork(ui: &Rc<WindowUi>, backend: &Rc<Backend>, id: &str) -> Result<()> {
    current_message(backend, id)?;
    let conversation = backend.conversation_repository.fork_at_message(id)?;
    let draft = super::prompt_text(&ui.entry);
    load_conversation(ui, backend, &conversation.id)?;
    ui.entry.buffer().set_text(&draft);
    super::folders::reveal(ui, backend, &conversation.id);
    super::show_chat(ui);
    super::workspace::sync_provider(ui, backend);
    super::reasoning::refresh(ui, backend);
    ui.entry.grab_focus();
    ui.toast_overlay.add_toast(adw::Toast::new(&gettext(
        "New chat created. The original conversation is unchanged.",
    )));
    Ok(())
}

fn edit_inline(ui: &Rc<WindowUi>, backend: &Rc<Backend>, id: &str) -> Result<()> {
    let message = current_message(backend, id)?;
    if message.role != MessageRole::User {
        return Err(MooseError::InvalidMessageRole);
    }
    let mut child = ui.messages.first_child();
    let row = loop {
        let Some(widget) = child else {
            return Err(MooseError::MessageNotFound);
        };
        if widget.widget_name() == id {
            break widget
                .downcast::<gtk::Box>()
                .map_err(|_| MooseError::MessageNotFound)?;
        }
        child = widget.next_sibling();
    };
    let content = gtk::Box::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .hexpand(true)
        .build();
    content.add_css_class("moose-inline-editor");
    let title = gtk::Label::builder()
        .label(gettext("Edit message"))
        .halign(Align::Start)
        .build();
    title.add_css_class("caption-heading");
    title.add_css_class("dim-label");
    let buffer = gtk::TextBuffer::new(None);
    buffer.set_text(&crate::i18n::message_text(&message.content));
    let editor = gtk::TextView::builder()
        .buffer(&buffer)
        .wrap_mode(gtk::WrapMode::WordChar)
        .accepts_tab(false)
        .left_margin(2)
        .right_margin(2)
        .top_margin(4)
        .bottom_margin(4)
        .pixels_below_lines(4)
        .hexpand(true)
        .build();
    editor.add_css_class("moose-inline-editor-text");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&editor)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .min_content_height(88)
        .max_content_height(300)
        .propagate_natural_height(true)
        .build();
    let footer = gtk::Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();
    let hint = gtk::Label::builder()
        .label(gettext("Previous versions are kept."))
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .build();
    hint.add_css_class("caption");
    hint.add_css_class("dim-label");
    if !backend
        .conversation_repository
        .message_assets(id)?
        .is_empty()
    {
        hint.set_label(&gettext("Attachments and previous versions are kept."));
    }
    let cancel = gtk::Button::with_label(&gettext("Cancel"));
    cancel.set_valign(Align::Center);
    cancel.set_tooltip_text(Some(&gettext("Cancel editing (Esc)")));
    cancel.add_css_class("flat");
    let send = gtk::Button::with_label(&gettext("Save & Send"));
    send.set_valign(Align::Center);
    send.set_tooltip_text(Some(&gettext(
        "Save and generate a new response (Ctrl+Enter)",
    )));
    send.add_css_class("suggested-action");
    send.set_sensitive(false);
    footer.append(&hint);
    footer.append(&cancel);
    footer.append(&send);
    content.append(&title);
    content.append(&scroll);
    content.append(&footer);
    let mut children = Vec::new();
    let mut child = row.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        children.push(widget);
    }
    for widget in &children {
        widget.set_visible(false);
    }
    row.append(&content);
    let weak_send = send.downgrade();
    let original = crate::i18n::message_text(&message.content)
        .trim()
        .to_string();
    buffer.connect_changed(move |buffer| {
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        if let Some(send) = weak_send.upgrade() {
            send.set_sensitive(!text.trim().is_empty() && text.trim() != original);
        }
    });
    let weak_row = row.downgrade();
    let weak_content = content.downgrade();
    cancel.connect_clicked(move |_| {
        let (Some(row), Some(content)) = (weak_row.upgrade(), weak_content.upgrade()) else {
            return;
        };
        for widget in &children {
            widget.set_visible(true);
        }
        if let Some(edit) = children
            .last()
            .and_then(|toolbar| toolbar.first_child())
            .and_then(|copy| copy.next_sibling())
        {
            edit.grab_focus();
        }
        row.remove(&content);
    });
    let weak_ui = Rc::downgrade(ui);
    let weak_backend = Rc::downgrade(backend);
    send.connect_clicked(move |_| {
        let (Some(ui), Some(backend)) = (weak_ui.upgrade(), weak_backend.upgrade()) else {
            return;
        };
        let content = buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .to_string();
        if submit_message(
            &ui,
            &backend,
            Submission::Edit {
                id: message.id.clone(),
                content,
            },
        ) {
            ui.entry.grab_focus();
        }
    });
    let controller = gtk::EventControllerKey::new();
    let weak_send = send.downgrade();
    let weak_cancel = cancel.downgrade();
    controller.connect_key_pressed(move |_, key, _, state| {
        if key == gtk::gdk::Key::Escape {
            if let Some(cancel) = weak_cancel.upgrade() {
                cancel.emit_clicked();
            }
            return glib::Propagation::Stop;
        }
        if matches!(key, gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter)
            && state.contains(gtk::gdk::ModifierType::CONTROL_MASK)
        {
            if let Some(send) = weak_send.upgrade().filter(|button| button.is_sensitive()) {
                send.emit_clicked();
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    content.add_controller(controller);
    editor.grab_focus();
    Ok(())
}

#[cfg(test)]
#[path = "message_actions_tests.rs"]
mod tests;
