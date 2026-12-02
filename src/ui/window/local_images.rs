use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, Ordering},
};

use gtk::{gdk, glib};

use crate::{
    attachments::{Asset, ImportedAsset, ocr},
    conversations::{Message, MessageStatus, MessageUpdate},
    local_images::{
        Catalog, EditMode, Engine, EnginePackage, MAX_PROMPT_CHARS, Model, Operation, Options,
        Request, error, recipe_for,
    },
    storage::ImageRequest,
};

use super::*;

mod managed_engine;
mod models;
mod profiles;
mod upscale;

const SETTINGS_SELECTED_IMAGE_MODELS: &str = "selected-image-models";

#[derive(Default)]
pub(super) struct State {
    active: RefCell<Option<ActiveJob>>,
    selected_models: RefCell<HashMap<String, String>>,
    model_operation: RefCell<Option<Operation>>,
    engine_candidate: RefCell<Option<EnginePackage>>,
    engine_last_checked: RefCell<Option<String>>,
}

fn engine_action_available(backend: &Backend) -> bool {
    !backend.has_generation() && backend.local_images.model_operation.borrow().is_none()
}

fn image_model_settings(backend: &Backend) -> Option<&gio::Settings> {
    backend.settings.as_ref().filter(|settings| {
        settings
            .settings_schema()
            .is_some_and(|schema| schema.has_key(SETTINGS_SELECTED_IMAGE_MODELS))
    })
}

fn model_selection_key(editing: bool) -> &'static str {
    if editing { "edit" } else { "create" }
}

fn remember_model(backend: &Backend, editing: bool, id: &str) {
    let key = model_selection_key(editing);
    let selected = {
        let mut selected = backend.local_images.selected_models.borrow_mut();
        if selected.get(key).map(String::as_str) == Some(id) {
            return;
        }
        selected.insert(key.to_owned(), id.to_owned());
        selected.clone()
    };
    if let Some(settings) = image_model_settings(backend)
        && let Err(error) = settings.set(SETTINGS_SELECTED_IMAGE_MODELS, selected)
    {
        crate::logging::record("WARN", "image-model.selection", &error.to_string());
    }
}

struct ActiveJob {
    message: String,
    conversation: String,
    operation: Operation,
    finishing: Arc<AtomicBool>,
}

impl State {
    pub(super) fn is_running(&self) -> bool {
        self.active.borrow().is_some()
    }

    pub(super) fn conversation(&self) -> Option<String> {
        self.active
            .borrow()
            .as_ref()
            .map(|job| job.conversation.clone())
    }

    pub(super) fn cancel(&self) -> bool {
        let active = self.active.borrow();
        if let Some(active) = active.as_ref() {
            active.operation.cancel();
            return true;
        }
        false
    }

    pub(super) fn shutdown(&self) {
        self.cancel();
        if let Some(operation) = self.model_operation.borrow().as_ref() {
            operation.cancel();
        }
    }
}

#[derive(Clone)]
enum Source {
    Stored(Asset),
    New(Rc<ImportedAsset>),
}

#[derive(Clone)]
enum Submission {
    New,
    Retry(String),
    Edit(String),
}

struct Generation {
    prompt: String,
    model: Model,
    options: Options,
    source: Option<Source>,
    submission: Submission,
}

pub(super) fn bind(ui: &Rc<WindowUi>, backend: &Rc<Backend>) {
    if let Some(settings) = image_model_settings(backend) {
        *backend.local_images.selected_models.borrow_mut() =
            settings.get(SETTINGS_SELECTED_IMAGE_MODELS);
    }
    let binding = |button: &gtk::Button, action: fn(&Rc<WindowUi>, &Rc<Backend>)| {
        let weak_ui = Rc::downgrade(ui);
        let weak_backend = Rc::downgrade(backend);
        button.connect_clicked(move |_| {
            if let (Some(ui), Some(backend)) = (weak_ui.upgrade(), weak_backend.upgrade()) {
                action(&ui, &backend);
            }
        });
    };
    binding(&ui.create_image_button, |ui, backend| {
        let source = backend
            .active_conversation_id
            .borrow()
            .as_deref()
            .and_then(|id| backend.conversation_repository.draft_assets(id).ok())
            .and_then(|assets| {
                let mut images = assets.into_iter().filter(|asset| asset.kind == "image");
                let image = images.next()?;
                images.next().is_none().then_some(Source::Stored(image))
            });
        show_generator(ui, backend, source, None, None);
    });
    binding(&ui.model_manager.image_models_button, open_model_manager);

    for action_name in [
        "edit-image",
        "save-image",
        "upscale-image",
        "regenerate-image",
        "edit-image-prompt",
    ] {
        let action = gio::SimpleAction::new(action_name, Some(glib::VariantTy::STRING));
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
            let result = match action_name {
                "edit-image" => backend.conversation_repository.asset(id).map(|asset| {
                    edit_asset(&ui, &backend, &asset);
                }),
                "save-image" => save_image(&ui, &backend, id),
                "upscale-image" => upscale::request(&ui, &backend, id),
                "edit-image-prompt" => prepare_retry(&ui, &backend, id, true),
                _ => prepare_retry(&ui, &backend, id, false),
            };
            if let Err(error) = result {
                toast(&ui, &crate::i18n::error_message(&error));
            }
        });
        ui.message_action_group.add_action(&action);
    }
}

fn open_model_manager(ui: &Rc<WindowUi>, backend: &Rc<Backend>) {
    let title = gettext("Image Models");
    let shell = ImageDialog::new(&title);
    let parent = shell.dialog.downgrade();
    models::push(ui, backend, &shell, false, move |ui, backend, model| {
        if let Some(dialog) = parent.upgrade() {
            remember_model(backend, false, &model);
            dialog.close();
            show_generator(ui, backend, None, None, Some(model));
        }
    });
    shell.dialog.present(Some(&ui.window));
}

pub(super) fn sync_controls(ui: &WindowUi, backend: &Backend) {
    ui.create_image_button
        .set_sensitive(!backend.has_generation());
    for name in ["edit-image", "regenerate-image", "edit-image-prompt"] {
        if let Some(action) = ui
            .message_action_group
            .lookup_action(name)
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(!backend.has_generation());
        }
    }
    if let Some(action) = ui
        .message_action_group
        .lookup_action("upscale-image")
        .and_downcast::<gio::SimpleAction>()
    {
        action.set_enabled(engine_action_available(backend));
    }
}

pub(super) fn edit_asset(ui: &Rc<WindowUi>, backend: &Rc<Backend>, asset: &Asset) {
    if asset.kind == "image" {
        show_generator(ui, backend, Some(Source::Stored(asset.clone())), None, None);
    }
}

fn prepare_retry(ui: &Rc<WindowUi>, backend: &Rc<Backend>, id: &str, edit: bool) -> Result<()> {
    let request = backend
        .conversation_repository
        .image_request(id)?
        .ok_or(MooseError::MessageNotFound)?;
    let prompt = backend.conversation_repository.image_prompt(id)?;
    let source = request
        .source_id
        .as_deref()
        .map(|id| {
            backend
                .conversation_repository
                .asset(id)
                .map(Source::Stored)
        })
        .transpose()?;
    let submission = if edit {
        Submission::Edit(backend.conversation_repository.image_prompt_id(id)?)
    } else {
        Submission::Retry(id.to_owned())
    };
    show_generator(
        ui,
        backend,
        source,
        Some((request, prompt, submission)),
        None,
    );
    Ok(())
}

fn show_generator(
    ui: &Rc<WindowUi>,
    backend: &Rc<Backend>,
    source: Option<Source>,
    previous: Option<(ImageRequest, String, Submission)>,
    preferred_model: Option<String>,
) {
    if backend.has_generation() {
        toast(ui, &gettext("Finish or stop the current generation first."));
        return;
    }
    let original_prompt = previous.as_ref().map(|(_, prompt, _)| prompt.clone());
    let title = gettext(if source.is_some() {
        gettext_noop("Edit Image")
    } else {
        gettext_noop("Create Image")
    });
    let shell = ImageDialog::new(&title);
    let (section, toolbar, page) = image_page(&title);
    let submit = gtk::Button::with_label(&gettext("Generate"));
    add_image_page_footer(&toolbar, &widgets::primary_action(&submit));
    let setup = adw::Banner::new("");
    page.set_banner(Some(&setup));

    let create = adw::PreferencesGroup::builder()
        .title(gettext("Prompt"))
        .build();
    let prompt = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(12)
        .bottom_margin(12)
        .left_margin(12)
        .right_margin(12)
        .build();
    let prompt_box = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(112)
        .max_content_height(200)
        .propagate_natural_height(true)
        .child(&prompt)
        .css_classes(["card"])
        .build();
    let placeholder = gtk::Label::builder()
        .halign(gtk::Align::Start)
        .valign(gtk::Align::Start)
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .wrap(true)
        .can_target(false)
        .css_classes(["dim-label"])
        .build();
    let editor = gtk::Overlay::builder().child(&prompt_box).build();
    editor.add_overlay(&placeholder);
    prompt
        .buffer()
        .set_text(original_prompt.as_deref().unwrap_or(""));
    if previous.is_none() && source.is_none() {
        prompt.buffer().set_text(&prompt_text(&ui.entry));
    }
    create.add(&editor);
    let error_label = status_label();
    create.add(&error_label);
    page.add(&create);

    let choices = adw::PreferencesGroup::new();
    let model = adw::ComboRow::builder()
        .title(gettext("Model"))
        .use_markup(false)
        .build();
    choices.add(&model);
    let image_settings = profiles::Controls::new(
        &shell.navigation,
        previous.as_ref().map(|(request, _, _)| request),
    );
    choices.add(&image_settings.profile);
    let manage = navigation_row(&gettext("Image Models"), Some("folder-symbolic"));
    choices.add(&manage);
    page.add(&choices);

    let input = adw::PreferencesGroup::new();
    let image = adw::ActionRow::builder()
        .title(gettext("Reference Image"))
        .use_markup(false)
        .build();
    let thumbnail = gtk::Picture::builder()
        .width_request(40)
        .height_request(40)
        .can_shrink(true)
        .content_fit(gtk::ContentFit::Contain)
        .build();
    let choose = gtk::Button::new();
    let clear = widgets::icon_button("edit-clear-symbolic", &gettext("Remove Reference Image"));
    for button in [&choose, &clear] {
        button.set_valign(gtk::Align::Center);
        image.add_suffix(button);
    }
    image.add_prefix(&thumbnail);
    input.add(&image);
    input.add(&image_settings.settings);
    page.add(&input);

    let source = Rc::new(RefCell::new(source));
    let models = Rc::new(RefCell::new(Vec::<Model>::new()));
    let engine_ready = Rc::new(Cell::new(false));
    let pending_model = Rc::new(RefCell::new(preferred_model.or_else(|| {
        previous
            .as_ref()
            .map(|(request, _, _)| request.model_id.clone())
    })));
    let visible_models = Rc::new(RefCell::new(Vec::<usize>::new()));
    let restoring_selection = Rc::new(Cell::new(false));

    let sync_source = {
        let source = Rc::clone(&source);
        let image = image.downgrade();
        let clear = clear.downgrade();
        let thumbnail = thumbnail.downgrade();
        let choose = choose.downgrade();
        let repository = backend.conversation_repository.clone();
        let optional = gettext("Optional");
        Rc::new(move || {
            let (Some(image), Some(clear), Some(thumbnail), Some(choose)) = (
                image.upgrade(),
                clear.upgrade(),
                thumbnail.upgrade(),
                choose.upgrade(),
            ) else {
                return;
            };
            let source = source.borrow();
            let editing = source.is_some();
            let (name, picture) = match source.as_ref() {
                Some(Source::Stored(asset)) => {
                    (asset.name.as_str(), repository.asset_bytes(&asset.id).ok())
                }
                Some(Source::New(asset)) => (asset.name.as_str(), Some(asset.payload.clone())),
                None => ("", None),
            };
            image.set_subtitle(if editing { name } else { &optional });
            choose.set_label(&gettext(if editing {
                gettext_noop("Replace…")
            } else {
                gettext_noop("Add Image…")
            }));
            clear.set_visible(editing);
            let texture = picture
                .and_then(|bytes| gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok());
            thumbnail.set_visible(texture.is_some());
            thumbnail.set_paintable(texture.as_ref());
        })
    };
    sync_source();

    let sync_models = {
        let model = model.downgrade();
        let backend = Rc::downgrade(backend);
        let controls = Rc::downgrade(&image_settings);
        let models = Rc::clone(&models);
        let source = Rc::clone(&source);
        let engine_ready = Rc::clone(&engine_ready);
        let toasts = shell.toasts.downgrade();
        let visible_models = Rc::clone(&visible_models);
        let restoring_selection = Rc::clone(&restoring_selection);
        let previous_mode = Cell::new(None);
        Rc::new(move |prefer: Option<&str>| {
            let (Some(model), Some(backend)) = (model.upgrade(), backend.upgrade()) else {
                return;
            };
            let editing = source.borrow().is_some();
            let current = visible_models
                .borrow()
                .get(model.selected() as usize)
                .and_then(|&index| models.borrow().get(index).map(|model| model.id.clone()));
            let remembered = backend
                .local_images
                .selected_models
                .borrow()
                .get(model_selection_key(editing))
                .cloned();
            let (first, second) = if previous_mode.replace(Some(editing)) == Some(editing) {
                (current.as_deref(), remembered.as_deref())
            } else {
                (remembered.as_deref(), current.as_deref())
            };
            let data = backend.paths.data_dir();
            let engine = Engine::find(data);
            engine_ready.set(engine.is_some());
            if let Some(controls) = controls.upgrade() {
                controls.check_processing(&backend, engine);
            }
            let catalog = Catalog::new(data);
            let available = catalog.list().unwrap_or_else(|error| {
                if let Some(toasts) = toasts.upgrade() {
                    toasts.add_toast(adw::Toast::new(&crate::i18n::error_message(&error)));
                }
                Vec::new()
            });
            let indices = available
                .iter()
                .enumerate()
                .filter_map(|(index, model)| {
                    (if editing {
                        model.edit != EditMode::None
                    } else {
                        model.can_generate
                    })
                    .then_some(index)
                })
                .collect::<Vec<_>>();
            let labels = indices
                .iter()
                .map(|index| available[*index].name.as_str())
                .collect::<Vec<_>>();
            let selected = [prefer, first, second]
                .into_iter()
                .flatten()
                .find_map(|id| indices.iter().position(|index| available[*index].id == id))
                .or_else(|| (!indices.is_empty()).then_some(0));
            let choices = gtk::StringList::new(&labels);
            *models.borrow_mut() = available;
            *visible_models.borrow_mut() = indices;
            restoring_selection.set(true);
            {
                let _freeze = model.freeze_notify();
                model.set_model(Some(&choices));
                model.set_selected(
                    selected.map_or(gtk::INVALID_LIST_POSITION, |value| value as u32),
                );
            }
            restoring_selection.set(false);
        })
    };

    let sync_submit = {
        let source = Rc::clone(&source);
        let visible_models = Rc::clone(&visible_models);
        let engine_ready = Rc::clone(&engine_ready);
        let model = model.downgrade();
        let submit = submit.downgrade();
        let prompt = prompt.downgrade();
        let placeholder = placeholder.downgrade();
        let error_label = error_label.downgrade();
        let setup = setup.downgrade();
        let manage = manage.downgrade();
        let section = section.downgrade();
        Rc::new(move || {
            let (
                Some(model),
                Some(submit),
                Some(prompt),
                Some(placeholder),
                Some(error_label),
                Some(setup),
                Some(manage),
                Some(section),
            ) = (
                model.upgrade(),
                submit.upgrade(),
                prompt.upgrade(),
                placeholder.upgrade(),
                error_label.upgrade(),
                setup.upgrade(),
                manage.upgrade(),
                section.upgrade(),
            )
            else {
                return;
            };
            let editing = source.borrow().is_some();
            let value = prompt_text(&prompt);
            submit.set_label(&gettext(if editing {
                gettext_noop("Edit")
            } else {
                gettext_noop("Generate")
            }));
            section.set_title(&gettext(if editing {
                gettext_noop("Edit Image")
            } else {
                gettext_noop("Create Image")
            }));
            let hint = gettext(if editing {
                gettext_noop("Describe what should change…")
            } else {
                gettext_noop("Describe the image you want to create…")
            });
            placeholder.set_label(&hint);
            placeholder.set_visible(value.is_empty());
            prompt.update_property(&[gtk::accessible::Property::Label(&hint)]);
            let empty = visible_models.borrow().is_empty();
            let notice = match (engine_ready.get(), empty, editing) {
                (false, _, _) => gettext("Install the local image engine to continue."),
                (true, true, true) => gettext("Download a model that can edit images."),
                (true, true, false) => gettext("Download a model to create images."),
                _ => String::new(),
            };
            setup.set_title(&notice);
            setup.set_button_label(Some(&gettext(if engine_ready.get() {
                gettext_noop("Get Models")
            } else {
                gettext_noop("Set Up")
            })));
            setup.set_revealed(!notice.is_empty());
            manage.set_visible(notice.is_empty());
            model.set_visible(!empty);
            let too_long = value.chars().count() > MAX_PROMPT_CHARS;
            submit.set_sensitive(
                engine_ready.get() && !empty && !too_long && !value.trim().is_empty(),
            );
            let message = if too_long {
                gettext("The image prompt is too long.")
            } else {
                String::new()
            };
            set_status(&error_label, &message);
        })
    };

    {
        let controls = Rc::downgrade(&image_settings);
        let models = Rc::clone(&models);
        let visible_models = Rc::clone(&visible_models);
        model.connect_selected_item_notify(move |row| {
            let Some(controls) = controls.upgrade() else {
                return;
            };
            let models = models.borrow();
            let selected = visible_models
                .borrow()
                .get(row.selected() as usize)
                .and_then(|&index| models.get(index));
            controls.set_model(selected);
        });
    }
    {
        let sync_models = Rc::clone(&sync_models);
        let sync_submit = Rc::clone(&sync_submit);
        let pending_model = Rc::clone(&pending_model);
        section.connect_showing(move |_| {
            let preferred = pending_model.borrow_mut().take();
            sync_models(preferred.as_deref());
            sync_submit();
        });
    }
    {
        let sync = Rc::clone(&sync_submit);
        prompt.buffer().connect_changed(move |_| sync());
    }
    {
        let sync = Rc::clone(&sync_submit);
        let backend = Rc::downgrade(backend);
        let source = Rc::clone(&source);
        let models = Rc::clone(&models);
        let visible_models = Rc::clone(&visible_models);
        model.connect_selected_notify(move |row| {
            sync();
            if !restoring_selection.get()
                && let Some(backend) = backend.upgrade()
                && let Some(&index) = visible_models.borrow().get(row.selected() as usize)
                && let Some(model) = models.borrow().get(index)
            {
                remember_model(&backend, source.borrow().is_some(), &model.id);
            }
        });
    }
    {
        let sync_models = Rc::clone(&sync_models);
        let sync_submit = Rc::clone(&sync_submit);
        let sync_source = Rc::clone(&sync_source);
        let source = Rc::clone(&source);
        clear.connect_clicked(move |_| {
            source.borrow_mut().take();
            sync_source();
            sync_models(None);
            sync_submit();
        });
    }
    {
        let parent = ui.window.clone();
        let dialog = shell.dialog.downgrade();
        let source = Rc::clone(&source);
        let error_label = error_label.clone();
        let handle = backend.runtime.handle().clone();
        choose.connect_clicked(move |button| {
            let picker = image_picker(&gettext("Choose Reference Image"));
            let parent = parent.clone();
            let button = button.clone();
            let dialog = dialog.clone();
            let source = Rc::clone(&source);
            let sync_models = Rc::clone(&sync_models);
            let sync_submit = Rc::clone(&sync_submit);
            let sync_source = Rc::clone(&sync_source);
            let status = error_label.clone();
            let handle = handle.clone();
            button.set_sensitive(false);
            glib::spawn_future_local(async move {
                if let Ok(file) = picker.open_future(Some(&parent)).await {
                    let name = file
                        .basename()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "reference.png".to_owned());
                    let result = match attachments::read_file(&file).await {
                        Ok(bytes) => handle
                            .spawn_blocking(move || prepare_image(name, bytes))
                            .await
                            .unwrap_or_else(|_| {
                                Err(error(gettext("The reference image could not be read.")))
                            }),
                        Err(error) => Err(error),
                    };
                    if dialog.upgrade().is_some() {
                        match result {
                            Ok(image) => {
                                *source.borrow_mut() = Some(Source::New(Rc::new(image)));
                                sync_source();
                                sync_models(None);
                                sync_submit();
                            }
                            Err(error) => set_status(&status, &crate::i18n::error_message(&error)),
                        }
                    }
                }
                button.set_sensitive(true);
            });
        });
    }
    {
        let dialog = shell.dialog.downgrade();
        let navigation = shell.navigation.downgrade();
        let toolbar = shell.toolbar.downgrade();
        let toasts = shell.toasts.downgrade();
        let ui = Rc::downgrade(ui);
        let backend = Rc::downgrade(backend);
        let source = Rc::clone(&source);
        let open_models = move || {
            let (
                Some(dialog),
                Some(navigation),
                Some(toolbar),
                Some(toasts),
                Some(ui),
                Some(backend),
            ) = (
                dialog.upgrade(),
                navigation.upgrade(),
                toolbar.upgrade(),
                toasts.upgrade(),
                ui.upgrade(),
                backend.upgrade(),
            )
            else {
                return;
            };
            let target = navigation.downgrade();
            let shell = ImageDialog {
                dialog,
                navigation,
                toolbar,
                toasts,
            };
            let pending_model = Rc::clone(&pending_model);
            let editing = source.borrow().is_some();
            models::push(&ui, &backend, &shell, editing, move |_, backend, id| {
                remember_model(backend, editing, &id);
                *pending_model.borrow_mut() = Some(id);
                if let Some(navigation) = target.upgrade() {
                    navigation.pop();
                }
            });
        };
        let open_from_banner = open_models.clone();
        manage.connect_activated(move |_| open_models());
        setup.connect_button_clicked(move |_| open_from_banner());
    }
    let weak_dialog = shell.dialog.downgrade();
    let weak_ui = Rc::downgrade(ui);
    let weak_backend = Rc::downgrade(backend);
    submit.connect_clicked(move |_| {
        let (Some(dialog), Some(ui), Some(backend)) = (
            weak_dialog.upgrade(),
            weak_ui.upgrade(),
            weak_backend.upgrade(),
        ) else {
            return;
        };
        let Some(index) = visible_models
            .borrow()
            .get(model.selected() as usize)
            .copied()
        else {
            return;
        };
        let prompt = prompt_text(&prompt);
        let options = image_settings.options();
        let mut submission = previous
            .as_ref()
            .map(|(_, _, submission)| submission.clone())
            .unwrap_or(Submission::New);
        if let Submission::Retry(id) = &submission
            && original_prompt.as_deref() != Some(prompt.as_str())
        {
            match backend.conversation_repository.image_prompt_id(id) {
                Ok(id) => submission = Submission::Edit(id),
                Err(error) => {
                    set_status(&error_label, &crate::i18n::error_message(&error));
                    return;
                }
            }
        }
        let model = models.borrow()[index].clone();
        let source = source.borrow().clone();
        let preference = previous
            .is_none()
            .then(|| (source.is_some(), model.id.clone()));
        let generation = Generation {
            prompt,
            model,
            options,
            source,
            submission,
        };
        match start(&ui, &backend, generation) {
            Ok(()) => {
                if let Some((editing, id)) = preference {
                    remember_model(&backend, editing, &id);
                }
                dialog.close();
            }
            Err(error) => set_status(&error_label, &crate::i18n::error_message(&error)),
        }
    });
    shell.navigation.push(&section);
    shell.dialog.present(Some(&ui.window));
}

fn start(ui: &Rc<WindowUi>, backend: &Rc<Backend>, job: Generation) -> Result<()> {
    if backend.has_generation()
        || backend.runtime_install.borrow().is_some()
        || backend.local_images.model_operation.borrow().is_some()
    {
        return Err(error(gettext("Finish the active operation first.")));
    }
    generation::retry_pending(backend)?;
    job.options.validate()?;
    let prompt = job.prompt.trim().to_owned();
    if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(error(gettext("Enter an image prompt.")));
    }
    if (job.source.is_some() && job.model.edit == EditMode::None)
        || (job.source.is_none() && !job.model.can_generate)
    {
        return Err(error(gettext(
            "This model does not support the selected operation.",
        )));
    }
    let engine = Engine::find(backend.paths.data_dir())
        .ok_or_else(|| error(Engine::unavailable_message()))?;
    let catalog = Catalog::new(backend.paths.data_dir());
    let files = catalog.files(&job.model)?;
    let sampling = recipe_for(&job.model).and_then(|recipe| recipe.sampling);
    let repository = &backend.conversation_repository;
    let (source_id, imported, input) = match job.source {
        Some(Source::Stored(asset)) => {
            let bytes = repository.asset_bytes(&asset.id)?;
            (Some(asset.id), None, Some(bytes))
        }
        Some(Source::New(asset)) => (None, Some((*asset).clone()), Some(asset.payload.clone())),
        None => (None, None, None),
    };
    let active = backend.active_conversation_id.borrow().clone();
    let conversation = if let Some(id) = active {
        id
    } else {
        if active_provider(backend).is_none() {
            let provider = backend.repository.ensure_managed_provider()?;
            *backend.provider.borrow_mut() = Some(provider.clone());
            apply_provider_state(ui, &Some(provider));
        }
        create_empty_conversation(ui, backend)?
    };
    let (retry, edited) = match &job.submission {
        Submission::New => (None, None),
        Submission::Retry(id) => (Some(id.as_str()), None),
        Submission::Edit(id) => (None, Some(id.as_str())),
    };
    let assistant = repository.begin_image(
        &conversation,
        &prompt,
        ImageRequest {
            model_id: job.model.id,
            model_name: job.model.name,
            source_id,
            options: job.options.clone(),
        },
        imported,
        retry,
        edited,
    )?;
    if let Ok(Some(chat)) = repository.get(&conversation)
        && chat.title == DEFAULT_CONVERSATION_TITLE
        && repository
            .list_messages(&conversation)
            .is_ok_and(|messages| messages.len() == 2)
    {
        let title: String = prompt
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(TITLE_MAX_CHARS)
            .collect();
        let _ = repository.update_title(ConversationTitleUpdate {
            id: conversation.clone(),
            title,
        });
    }

    let operation = Operation::default();
    let finishing = Arc::new(AtomicBool::new(false));
    *backend.local_images.active.borrow_mut() = Some(ActiveJob {
        message: assistant.id.clone(),
        conversation: conversation.clone(),
        operation: operation.clone(),
        finishing: Arc::clone(&finishing),
    });
    show_chat(ui);
    ui.message_stack.set_visible_child_name("messages");
    update_window_title(ui, backend);
    conversation_list::refresh(ui, backend);
    conversation_list::select(ui, &conversation);
    generation::sync_controls(ui, backend);
    message_actions::refresh(ui, backend);
    scroll_chat_to_bottom(ui);

    let image_name = format!(
        "image-{}.png",
        assistant.id.get(24..).unwrap_or(&assistant.id)
    );
    let cache = backend.paths.cache_dir().join("image-work");
    let request = Request {
        prompt,
        options: job.options,
        source: input,
        files,
        edit: job.model.edit,
        sampling,
    };
    let work = operation.clone();
    let task = backend.runtime.spawn_blocking(move || {
        let sampling = Arc::clone(&finishing);
        let bytes = engine.generate(&cache, request, &work, move |completed, total| {
            if completed == total {
                sampling.store(true, Ordering::Relaxed);
            }
        })?;
        work.check()?;
        finishing.store(true, Ordering::Relaxed);
        prepare_image(image_name, bytes)
    });
    let weak_ui = Rc::downgrade(ui);
    let backend = Rc::clone(backend);
    glib::spawn_future_local(async move {
        let result = task
            .await
            .unwrap_or_else(|_| Err(error(gettext("The image engine stopped unexpectedly."))));
        backend.local_images.active.borrow_mut().take();
        let mut completed = false;
        let final_result = if operation.is_cancelled() {
            backend
                .conversation_repository
                .update_message(MessageUpdate::cancelled(&assistant.id, ""))
                .map(|_| ())
        } else {
            match result.and_then(|image| {
                backend
                    .conversation_repository
                    .complete_image(&assistant.id, image)
            }) {
                Ok(()) => {
                    completed = true;
                    Ok(())
                }
                Err(error) => backend
                    .conversation_repository
                    .update_message(MessageUpdate::failed(
                        &assistant.id,
                        crate::i18n::error_message(&error),
                    ))
                    .map(|_| ()),
            }
        };
        if let Some(ui) = weak_ui.upgrade() {
            if let Err(error) = final_result {
                toast(&ui, &crate::i18n::error_message(&error));
            }
            generation::sync_controls(&ui, &backend);
            message_actions::refresh_message(&ui, &backend, &assistant.id);
            conversation_list::refresh(&ui, &backend);
            workspace::sync_provider(&ui, &backend);
            if completed {
                generation::notify(&ui, &backend, &conversation, &gettext("Image ready"));
            }
        }
    });
    Ok(())
}

fn prepare_image(name: String, bytes: Vec<u8>) -> Result<ImportedAsset> {
    let job = ocr::Job::new(String::new(), std::path::PathBuf::new());
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && !bytes.starts_with(&[0xff, 0xd8, 0xff])
        && bytes.get(8..12) != Some(b"WEBP")
    {
        return Err(error(gettext("Choose a PNG, JPEG, or WebP image.")));
    }
    attachments::prepare_image(name, bytes, &job)
}

pub(super) fn append_job_status(
    backend: &Backend,
    row: &gtk::Box,
    message: &Message,
    request: &ImageRequest,
) {
    if message.status == MessageStatus::Complete {
        return;
    }
    let title = gettext(match message.status {
        MessageStatus::Streaming => {
            if request.source_id.is_some() {
                gettext_noop("Editing Image…")
            } else {
                gettext_noop("Generating Image…")
            }
        }
        MessageStatus::Cancelled => gettext_noop("Image Generation Cancelled"),
        _ => gettext_noop("Image Generation Failed"),
    });
    if message.status == MessageStatus::Streaming {
        let active = backend.local_images.active.borrow();
        if let Some(job) = active.as_ref().filter(|job| job.message == message.id) {
            row.append(&image_placeholder(&title, &request.options, job));
            return;
        }
    }
    let subtitle = if message.status == MessageStatus::Failed {
        message.content.as_str()
    } else {
        ""
    };
    let status = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .use_markup(false)
        .subtitle_lines(3)
        .build();
    status.add_css_class("card");
    row.append(&status);
}

fn image_placeholder(title: &str, options: &Options, job: &ActiveJob) -> gtk::Box {
    let frame = attachments::image::placeholder(options.width as i32, options.height as i32);
    let status = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .wrap(true)
        .css_classes(["caption", "dim-label"])
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.set_halign(gtk::Align::Start);
    content.append(&frame);
    content.append(&status);

    let finishing = Arc::clone(&job.finishing);
    let operation = job.operation.clone();
    let frame = frame.downgrade();
    let status = status.downgrade();
    let mut showing_finishing = false;
    glib::timeout_add_local(Duration::from_millis(120), move || {
        let (Some(frame), Some(status)) = (frame.upgrade(), status.upgrade()) else {
            return glib::ControlFlow::Break;
        };
        if operation.is_cancelled() {
            frame.remove_css_class("shimmer");
            status.set_label(&gettext("Cancelling…"));
            return glib::ControlFlow::Break;
        }
        let settings = frame.settings();
        if settings.is_gtk_enable_animations()
            && settings.gtk_interface_reduced_motion() != gtk::ReducedMotion::Reduce
        {
            frame.add_css_class("shimmer");
        } else {
            frame.remove_css_class("shimmer");
        }
        if !showing_finishing && finishing.load(Ordering::Relaxed) {
            status.set_label(&gettext("Finishing Image…"));
            showing_finishing = true;
        }
        glib::ControlFlow::Continue
    });
    content
}

fn save_image(ui: &Rc<WindowUi>, backend: &Backend, id: &str) -> Result<()> {
    let asset = backend.conversation_repository.asset(id)?;
    if asset.kind != "image" {
        return Ok(());
    }
    let bytes = backend.conversation_repository.asset_original_bytes(id)?;
    let picker = gtk::FileDialog::builder()
        .title(gettext("Save Image"))
        .initial_name(&asset.name)
        .build();
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        if let Ok(file) = picker.save_future(Some(&ui.window)).await {
            match file
                .replace_contents_future(
                    bytes,
                    None,
                    false,
                    gio::FileCreateFlags::REPLACE_DESTINATION,
                )
                .await
            {
                Ok(_) => toast(&ui, &gettext("Image saved")),
                Err((_, error)) => toast(&ui, &error.to_string()),
            }
        }
    });
    Ok(())
}

fn image_picker(title: &str) -> gtk::FileDialog {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&gettext("Images")));
    for mime in ["image/png", "image/jpeg", "image/webp"] {
        filter.add_mime_type(mime);
    }
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    gtk::FileDialog::builder()
        .title(title)
        .filters(&filters)
        .default_filter(&filter)
        .build()
}

struct ImageDialog {
    dialog: adw::Dialog,
    navigation: adw::NavigationView,
    toolbar: adw::ToolbarView,
    toasts: adw::ToastOverlay,
}

impl ImageDialog {
    fn new(title: &str) -> Self {
        let navigation = adw::NavigationView::new();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&navigation));
        let toolbar = adw::ToolbarView::builder()
            .content(&toasts)
            .bottom_bar_style(adw::ToolbarStyle::Raised)
            .build();
        let dialog = adw::Dialog::builder()
            .title(title)
            .content_width(590)
            .content_height(630)
            .child(&toolbar)
            .build();
        Self {
            dialog,
            navigation,
            toolbar,
            toasts,
        }
    }
}

fn image_page(title: &str) -> (adw::NavigationPage, adw::ToolbarView, adw::PreferencesPage) {
    let content = adw::PreferencesPage::new();
    let toolbar = adw::ToolbarView::builder().content(&content).build();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    (adw::NavigationPage::new(&toolbar, title), toolbar, content)
}

fn add_image_page_footer(toolbar: &adw::ToolbarView, action: &impl IsA<gtk::Widget>) {
    let footer = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_top(12)
        .margin_bottom(20)
        .margin_start(24)
        .margin_end(24)
        .build();
    footer.append(action);
    toolbar.set_bottom_bar_style(adw::ToolbarStyle::Flat);
    toolbar.add_bottom_bar(&footer);
}

fn navigation_row(title: &str, icon: Option<&str>) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .activatable(true)
        .use_markup(false)
        .build();
    if let Some(icon) = icon {
        row.add_prefix(&gtk::Image::from_icon_name(icon));
    }
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row
}

fn status_label() -> gtk::Label {
    let label = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();
    label.add_css_class("error");
    label
}

fn set_status(label: &gtk::Label, text: &str) {
    label.set_label(text);
    label.set_visible(!text.is_empty());
}

fn toast(ui: &WindowUi, text: &str) {
    ui.toast_overlay.add_toast(adw::Toast::new(text));
}
