use crate::i18n::{gettext, gettext_f, gettext_noop};

use super::*;
use crate::{conversations::Message, storage::MessageDetails};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Context {
    pub(super) conversation_id: String,
    pub(super) model: String,
    reasoning: String,
    tools: Vec<crate::tools::ToolExecution>,
    tool_notice: String,
    is_document: bool,
    document_body: String,
    document_prefix_bytes: usize,
    started: Option<Instant>,
    pub(super) finished: Option<Instant>,
    reasoning_started: Option<Instant>,
    reasoning_finished: Option<Instant>,
    checkpoint: Option<Instant>,
    usage_updated: Option<Instant>,
    save_error_shown: bool,
    pub(super) pending_status: Option<&'static str>,
    pub(super) title_generation: Option<tokio::task::JoinHandle<()>>,
    usage: Option<crate::chat::context::ContextUsage>,
    context_window: Option<usize>,
    history_omitted: usize,
    output_start: usize,
    reasoning_start: usize,
}

impl Context {
    pub(super) fn cancel_title(&mut self) {
        if let Some(handle) = self.title_generation.take() {
            handle.abort();
        }
    }

    fn elapsed_ms(&self) -> i64 {
        self.started
            .map(|start| {
                self.finished
                    .unwrap_or_else(Instant::now)
                    .duration_since(start)
                    .as_millis() as i64
            })
            .unwrap_or(0)
    }

    fn reasoning_ms(&self) -> i64 {
        self.reasoning_started
            .map(|start| {
                self.reasoning_finished
                    .or(self.finished)
                    .unwrap_or_else(Instant::now)
                    .duration_since(start)
                    .as_millis() as i64
            })
            .unwrap_or(0)
    }

    fn details(&self) -> MessageDetails {
        MessageDetails {
            tools: self.tools.clone(),
            tool_notice: self.tool_notice.clone(),
            model: self.model.clone(),
            reasoning: self.reasoning.clone(),
            reasoning_ms: self.reasoning_ms(),
            elapsed_ms: self.elapsed_ms(),
        }
    }
}

pub(super) fn is_visible(backend: &Backend) -> bool {
    backend.active_conversation_id.borrow().as_deref()
        == Some(backend.generation_context.borrow().conversation_id.as_str())
}

pub(super) fn context_usage(backend: &Backend) -> Option<crate::chat::context::ContextUsage> {
    if backend.active_generation.borrow().is_none() || !is_visible(backend) {
        return None;
    }
    let context = backend.generation_context.borrow();
    let mut usage = context.usage?;
    usage.window = usage.window.or(context.context_window);
    usage.omitted_messages = usage
        .omitted_messages
        .saturating_add(context.history_omitted);
    let content = backend.active_assistant_content.borrow();
    let output = content.get(context.output_start..).unwrap_or_default();
    let reasoning = context
        .reasoning
        .get(context.reasoning_start..)
        .unwrap_or_default();
    usage.tokens = usage
        .tokens
        .saturating_add(crate::chat::context::estimate_text_tokens(output))
        .saturating_add(crate::chat::context::estimate_text_tokens(reasoning));
    usage.estimated |= !output.is_empty() || !reasoning.is_empty();
    Some(usage)
}

pub(super) fn sync_controls(ui: &WindowUi, backend: &Backend) {
    let running = backend.has_generation();
    let image_conversation = backend.local_images.conversation();
    let visible = (if let Some(conversation) = image_conversation.as_deref() {
        backend.active_conversation_id.borrow().as_deref() == Some(conversation)
    } else {
        is_visible(backend)
    }) && ui.content_stack.visible_child_name().as_deref() == Some("chat");
    ui.stop_button.set_sensitive(running);
    ui.stop_button
        .set_tooltip_text(Some(&gettext(if image_conversation.is_some() {
            gettext_noop("Stop Image Generation")
        } else if visible {
            gettext_noop("Stop Response")
        } else {
            gettext_noop("Stop Background Response")
        })));
    ui.generation_banner
        .set_title(&gettext(if image_conversation.is_some() {
            gettext_noop("An image is being generated in another chat")
        } else {
            gettext_noop("A response is being generated in another chat")
        }));
    ui.generation_banner.set_revealed(running && !visible);
    message_actions::set_enabled(ui, !running);
    ui.send_button.set_tooltip_text(Some(&gettext(if running {
        gettext_noop("Wait for the current response, or stop it to send this draft")
    } else {
        gettext_noop("Send Message")
    })));
    update_send_button(ui);
    composer_commands::refresh(ui, backend);
    document_creation::sync_controls(ui, backend);
    super::local_images::sync_controls(ui, backend);
    super::context_usage::refresh(ui, backend);
}

pub(super) fn bind(ui: &Rc<WindowUi>, backend: &Rc<Backend>) {
    let target_ui = Rc::clone(ui);
    let target_backend = Rc::clone(backend);
    ui.content_stack
        .connect_visible_child_name_notify(move |_| sync_controls(&target_ui, &target_backend));
    let target_ui = Rc::clone(ui);
    let target_backend = Rc::clone(backend);
    ui.generation_banner.connect_button_clicked(move |_| {
        let id = target_backend
            .local_images
            .conversation()
            .unwrap_or_else(|| {
                target_backend
                    .generation_context
                    .borrow()
                    .conversation_id
                    .clone()
            });
        open(&target_ui, &target_backend, &id);
    });
    let action = gio::SimpleAction::new("open-conversation", Some(gtk::glib::VariantTy::STRING));
    let target_ui = Rc::clone(ui);
    let target_backend = Rc::clone(backend);
    action.connect_activate(move |_, parameter| {
        if let Some(id) = parameter.and_then(|value| value.str()) {
            open(&target_ui, &target_backend, id);
            target_ui.window.present();
        }
    });
    if let Some(app) = ui.window.application() {
        app.add_action(&action);
    }
}

pub(super) fn open(ui: &Rc<WindowUi>, backend: &Rc<Backend>, id: &str) {
    match load_conversation(ui, backend, id) {
        Ok(()) => {
            show_chat(ui);
            sync_controls(ui, backend);
            workspace::sync_provider(ui, backend);
            reasoning::refresh(ui, backend);
            super::folders::reveal(ui, backend, id);
        }
        Err(error) => ui.toast_overlay.add_toast(adw::Toast::new(&gettext_f(
            "Chat could not be opened: {error}",
            &[("error", &(error).to_string())],
        ))),
    }
}

pub(super) fn persist(backend: &Backend, status: &str) -> Result<()> {
    let Some(id) = backend.active_assistant_message_id.borrow().clone() else {
        return Ok(());
    };
    let mut details = backend.generation_context.borrow().details();
    if status != "streaming" {
        for tool in &mut details.tools {
            if tool.status == crate::tools::ToolStatus::Running {
                tool.status = crate::tools::ToolStatus::Cancelled;
            }
        }
    }
    backend.conversation_repository.save_response(
        &id,
        &backend.active_assistant_content.borrow(),
        status,
        &details,
    )?;
    let context = backend.generation_context.borrow();
    if context.is_document {
        backend
            .conversation_repository
            .save_document_content(&id, &context.document_body)?;
    }
    Ok(())
}

pub(super) fn append_live(ui: &WindowUi, backend: &Backend, message: &Message) {
    let live = chat_view::append_streaming_message(&ui.messages, Some(&message.created_at));
    if let Some(row) = ui.messages.last_child() {
        row.set_widget_name(&message.id);
        if let Some(row) = row.downcast_ref::<gtk::Box>()
            && let Err(error) = document_creation::append(backend, row, message)
        {
            ui.toast_overlay
                .add_toast(adw::Toast::new(&crate::i18n::error_message(&error)));
        }
    }
    *ui.streaming_message.borrow_mut() = Some(live);
    update_live(ui, backend);
}

fn update_live(ui: &WindowUi, backend: &Backend) {
    if !is_visible(backend) {
        return;
    }
    if let Some(live) = ui.streaming_message.borrow().as_ref() {
        let context = backend.generation_context.borrow();
        chat_view::update_streaming_message(
            live,
            &backend.active_assistant_content.borrow(),
            &context.reasoning,
            (context.elapsed_ms() / 1000) as u64,
            context.reasoning_ms(),
            context.reasoning_started.is_some() && context.reasoning_finished.is_none(),
            context
                .tools
                .iter()
                .find(|tool| tool.status == crate::tools::ToolStatus::Running)
                .map(|tool| tool.running_label()),
        );
        chat_view::update_tool_activity(live, &context.tools, &context.tool_notice);
    }
    let refresh_usage = {
        let mut context = backend.generation_context.borrow_mut();
        let due = context
            .usage_updated
            .is_none_or(|last| last.elapsed() >= Duration::from_millis(250));
        if due {
            context.usage_updated = Some(Instant::now());
        }
        due
    };
    if refresh_usage {
        super::context_usage::refresh_live(ui, backend);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn start(
    ui: &Rc<WindowUi>,
    backend: &Rc<Backend>,
    provider: Provider,
    conversation_id: String,
    model: String,
    request: ChatRequest,
    assistant: Message,
    web: Option<crate::tools::web::WebConfig>,
    document: Option<crate::documents::DocumentJob>,
    clear_draft: bool,
    mut title_prompt: Option<String>,
) {
    backend.generation_context.borrow_mut().cancel_title();
    let title_provider = provider.clone();
    let title_context = request.options.as_ref().and_then(|options| options.num_ctx);
    let context_destination = crate::providers::policy::destination(&provider);
    let context_window = model_context_window(ui, &provider, &model, title_context);
    let usage = super::context_usage::estimate_request(&request, context_window).ok();
    let history_omitted = backend
        .conversation_repository
        .list_messages(&conversation_id)
        .map(|messages| {
            messages
                .len()
                .saturating_sub(1)
                .saturating_sub(crate::chat::runner::conversation_messages(&request))
        })
        .unwrap_or_default();
    let assistant_id = assistant.id.clone();
    *backend.active_assistant_message_id.borrow_mut() = Some(assistant_id.clone());
    backend.active_assistant_content.borrow_mut().clear();
    *backend.generation_context.borrow_mut() = Context {
        conversation_id: conversation_id.clone(),
        model: model.clone(),
        is_document: document.is_some(),
        document_prefix_bytes: document.as_ref().map_or(0, |job| job.content.len()),
        document_body: document.map(|job| job.content).unwrap_or_default(),
        started: Some(Instant::now()),
        checkpoint: Some(Instant::now()),
        usage,
        context_window,
        history_omitted,
        ..Context::default()
    };
    if clear_draft {
        clear_prompt(&ui.entry);
        if let Err(error) = workspace::save(ui, backend) {
            ui.toast_overlay.add_toast(adw::Toast::new(&gettext_f(
                "Draft could not be cleared: {error}",
                &[("error", &(error).to_string())],
            )));
        }
    }
    attachments::refresh(ui, backend);
    ui.message_stack.set_visible_child_name("messages");
    let (sender, receiver) = mpsc::channel();
    let paths = backend.paths.clone();
    let managed_ollama = Arc::clone(&backend.managed_ollama);
    let managed_gpu = backend.managed_gpu.borrow().clone();
    let policy = backend.network_policy.clone();
    let web = web.map(|config| crate::tools::web::WebSession::new(config, policy.clone()));
    let handle = backend.runtime.spawn(async move {
        let result = async {
            let client =
                prepared_provider_client(paths, managed_ollama, managed_gpu, provider, policy)
                    .await?;
            crate::chat::runner::run(&client, request, web, |event| {
                use crate::chat::runner::ResponseEvent;
                let event = match event {
                    ResponseEvent::Context(usage) => ChatUiEvent::Context(usage),
                    ResponseEvent::Token(token) => ChatUiEvent::Token(token),
                    ResponseEvent::Thinking(token) => ChatUiEvent::Thinking(token),
                    ResponseEvent::Tool(tool) => ChatUiEvent::Tool(tool),
                    ResponseEvent::Notice(notice) => ChatUiEvent::ToolNotice(notice),
                    ResponseEvent::Done => ChatUiEvent::Done,
                };
                sender.send(event).map_err(|_| {
                    MooseError::ProviderRequest(gettext("The conversation was closed."))
                })
            })
            .await
        }
        .await;
        if let Err(error) = result {
            let event = match error {
                MooseError::ResponseLimit => ChatUiEvent::Incomplete,
                error => ChatUiEvent::Failed(crate::i18n::error_message(&error)),
            };
            let _ = sender.send(event);
        }
    });
    *backend.active_generation.borrow_mut() = Some(handle);
    message_actions::refresh(ui, backend);
    scroll_chat_to_bottom(ui);
    sync_controls(ui, backend);
    conversation_list::refresh(ui, backend);
    let ui = Rc::clone(ui);
    let backend = Rc::clone(backend);
    gtk::glib::timeout_add_local(Duration::from_millis(40), move || {
        if backend.active_assistant_message_id.borrow().as_deref() != Some(&assistant_id) {
            return gtk::glib::ControlFlow::Break;
        }
        let mut end = None;
        for _ in 0..512 {
            match receiver.try_recv() {
                Ok(ChatUiEvent::Context(usage)) => {
                    if !usage.estimated
                        && let (Some(configured), Some(window)) = (title_context, usage.window)
                    {
                        super::context_usage::remember_window(
                            &ui,
                            &context_destination,
                            &model,
                            configured,
                            window,
                        );
                    }
                    let mut context = backend.generation_context.borrow_mut();
                    context.usage = Some(usage);
                    context.output_start = backend.active_assistant_content.borrow().len();
                    context.reasoning_start = context.reasoning.len();
                }
                Ok(ChatUiEvent::Tool(tool)) => {
                    let mut context = backend.generation_context.borrow_mut();
                    if context.is_document && tool.status == crate::tools::ToolStatus::Running {
                        let prefix = context.document_prefix_bytes;
                        context.document_body.truncate(prefix);
                    }
                    if let Some(previous) =
                        context.tools.iter_mut().find(|entry| entry.id == tool.id)
                    {
                        *previous = tool;
                    } else {
                        context.tools.push(tool);
                    }
                }
                Ok(ChatUiEvent::ToolNotice(notice)) => {
                    backend.generation_context.borrow_mut().tool_notice = notice;
                }
                Ok(ChatUiEvent::Token(token)) => {
                    if !token.is_empty() {
                        let mut context = backend.generation_context.borrow_mut();
                        if context.reasoning_started.is_some()
                            && context.reasoning_finished.is_none()
                        {
                            context.reasoning_finished = Some(Instant::now());
                        }
                        backend
                            .active_assistant_content
                            .borrow_mut()
                            .push_str(&token);
                        if context.is_document {
                            context.document_body.push_str(&token);
                        }
                    }
                }
                Ok(ChatUiEvent::Thinking(token)) => {
                    let mut context = backend.generation_context.borrow_mut();
                    context.reasoning_started.get_or_insert_with(Instant::now);
                    context.reasoning_finished = None;
                    context.reasoning.push_str(&token);
                }
                Ok(ChatUiEvent::Done) => {
                    end = Some((AssistantMessageEnd::Complete, None));
                    break;
                }
                Ok(ChatUiEvent::Incomplete) => {
                    end = Some((AssistantMessageEnd::Incomplete, None));
                    break;
                }
                Ok(ChatUiEvent::Failed(error)) => {
                    end = Some((AssistantMessageEnd::Failed, Some(error)));
                    break;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    end = Some((
                        AssistantMessageEnd::Failed,
                        Some(gettext(
                            "The connection closed before the response finished",
                        )),
                    ));
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        if let Some((status, error)) = end {
            let completed = matches!(status, AssistantMessageEnd::Complete);
            let incomplete = matches!(status, AssistantMessageEnd::Incomplete);
            if completed && backend.active_assistant_content.borrow().trim().is_empty() {
                *backend.active_assistant_content.borrow_mut() =
                    crate::chat::EMPTY_RESPONSE.to_string();
            }
            backend.active_generation.borrow_mut().take();
            let saved = match persist_active_assistant_message(&backend, status) {
                Ok(()) => true,
                Err(error) => {
                    if is_visible(&backend)
                        && let Some(live) = ui.streaming_message.borrow().as_ref()
                    {
                        let context = backend.generation_context.borrow();
                        chat_view::finish_streaming_message(
                            live,
                            &backend.active_assistant_content.borrow(),
                            &context.reasoning,
                            (context.elapsed_ms() / 1000) as u64,
                            context.reasoning_ms(),
                            &context.tools,
                        );
                        chat_view::update_tool_activity(live, &context.tools, &context.tool_notice);
                    }
                    ui.toast_overlay.add_toast(adw::Toast::new(&gettext_f(
                        "Response could not be saved: {error}",
                        &[("error", &(error).to_string())],
                    )));
                    false
                }
            };
            finish_generation(&ui);
            if saved && is_visible(&backend) {
                message_actions::refresh_message(&ui, &backend, &assistant_id);
            }
            if saved && completed && backend.generation_context.borrow().is_document {
                document_creation::generate(&ui, &backend, &assistant_id, None);
            }
            workspace::sync_provider(&ui, &backend);
            sync_controls(&ui, &backend);
            conversation_list::refresh(&ui, &backend);
            if let Some(error) = error {
                crate::logging::record("ERROR", "generation.failed", &error);
                ui.toast_overlay.add_toast(adw::Toast::new(&gettext_f(
                    "Generation failed: {error}",
                    &[("error", &(error).to_string())],
                )));
            }
            if incomplete {
                let notice = MooseError::ResponseLimit.to_string();
                crate::logging::record("WARN", "generation.incomplete", &notice);
                ui.toast_overlay.add_toast(adw::Toast::new(&notice));
            }
            let title = gettext(if completed {
                gettext_noop("Response ready")
            } else if incomplete {
                gettext_noop("Response incomplete")
            } else {
                gettext_noop("Response interrupted")
            });
            notify(&ui, &backend, &conversation_id, &title);
            if saved
                && (completed || incomplete)
                && let Some(prompt) = title_prompt.take()
            {
                generate_conversation_title(
                    &ui,
                    &backend,
                    title_provider.clone(),
                    conversation_id.clone(),
                    prompt,
                    model.clone(),
                    title_context,
                );
            }
            return gtk::glib::ControlFlow::Break;
        }
        update_live(&ui, &backend);
        let checkpoint_due = backend
            .generation_context
            .borrow()
            .checkpoint
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(1));
        if checkpoint_due {
            if let Err(error) = persist(&backend, "streaming") {
                let mut context = backend.generation_context.borrow_mut();
                if !context.save_error_shown {
                    ui.toast_overlay.add_toast(adw::Toast::new(&gettext_f(
                        "Response could not be saved: {error}",
                        &[("error", &(error).to_string())],
                    )));
                    context.save_error_shown = true;
                }
            }
            backend.generation_context.borrow_mut().checkpoint = Some(Instant::now());
        }
        gtk::glib::ControlFlow::Continue
    });
}

pub(super) fn notify(ui: &Rc<WindowUi>, backend: &Rc<Backend>, conversation_id: &str, title: &str) {
    if backend.active_conversation_id.borrow().as_deref() != Some(conversation_id)
        || ui.content_stack.visible_child_name().as_deref() != Some("chat")
    {
        let toast = adw::Toast::builder()
            .title(title)
            .button_label(gettext("Open"))
            .timeout(8)
            .build();
        let target_ui = Rc::clone(ui);
        let target_backend = Rc::clone(backend);
        let id = conversation_id.to_string();
        toast.connect_button_clicked(move |_| open(&target_ui, &target_backend, &id));
        ui.toast_overlay.add_toast(toast);
    }
    if !ui.window.is_active()
        && let Some(app) = ui.window.application()
    {
        let notification = gio::Notification::new(title);
        if let Ok(Some(conversation)) = backend.conversation_repository.get(conversation_id) {
            notification.set_body(Some(&crate::i18n::conversation_title(&conversation.title)));
        }
        notification.set_default_action_and_target_value(
            "app.open-conversation",
            Some(&conversation_id.to_variant()),
        );
        app.send_notification(Some(conversation_id), &notification);
    }
}

pub(super) fn retry_pending(backend: &Backend) -> Result<()> {
    let status = backend.generation_context.borrow().pending_status;
    if let Some(status) = status {
        persist(backend, status)?;
        backend.active_assistant_message_id.borrow_mut().take();
        backend.active_assistant_content.borrow_mut().clear();
        backend.generation_context.borrow_mut().pending_status = None;
    }
    Ok(())
}
