use crate::local_images::{MODEL_GROUPS, Recipe, Upscaler};

use super::*;

type SelectModel = dyn Fn(&Rc<WindowUi>, &Rc<Backend>, String);

struct Manager {
    dialog: glib::WeakRef<adw::Dialog>,
    navigation: glib::WeakRef<adw::NavigationView>,
    toolbar: glib::WeakRef<adw::ToolbarView>,
    toasts: glib::WeakRef<adw::ToastOverlay>,
    library: adw::PreferencesGroup,
    rows: gtk::ListBox,
    empty: adw::StatusPage,
    browse_models: adw::ActionRow,
    available: Vec<gtk::ListBox>,
    engine_entry: adw::ActionRow,
    image_tools: adw::PreferencesGroup,
    activity: gtk::Box,
    activity_title: gtk::Label,
    activity_progress: gtk::ProgressBar,
    cancel_activity: gtk::Button,
    editing: bool,
    select_model: Box<SelectModel>,
}

impl Manager {
    fn notify(&self, message: &str) {
        if let Some(toasts) = self.toasts.upgrade() {
            toasts.add_toast(adw::Toast::new(message));
        }
    }

    fn set_busy(&self, busy: bool) {
        if let Some(dialog) = self.dialog.upgrade() {
            dialog.set_can_close(!busy);
        }
        if let Some(page) = self.navigation.upgrade().and_then(|nav| nav.visible_page()) {
            page.set_can_pop(!busy);
        }
    }
}

pub(super) fn push(
    ui: &Rc<WindowUi>,
    backend: &Rc<Backend>,
    shell: &ImageDialog,
    editing: bool,
    select_model: impl Fn(&Rc<WindowUi>, &Rc<Backend>, String) + 'static,
) {
    let (section, _, page) = image_page(&gettext("Image Models"));
    let library = adw::PreferencesGroup::builder()
        .title(gettext("Installed Models"))
        .build();
    let rows = model_list();
    library.add(&rows);
    let browse_title = gettext(if editing {
        gettext_noop("Browse Editing Models")
    } else {
        gettext_noop("Browse Models")
    });
    let browse_empty = gtk::Button::builder()
        .label(&browse_title)
        .halign(gtk::Align::Center)
        .css_classes(["suggested-action", "pill"])
        .build();
    let empty = adw::StatusPage::builder()
        .title(gettext("No Models Installed"))
        .description(gettext(if editing {
            gettext_noop("Download a model that can edit images on this device.")
        } else {
            gettext_noop("Download a model to generate images on this device.")
        }))
        .icon_name("image-x-generic-symbolic")
        .css_classes(["compact"])
        .child(&browse_empty)
        .build();
    library.add(&empty);

    let get_models = adw::PreferencesGroup::new();
    let browse_models = navigation_row(&browse_title, Some("folder-download-symbolic"));
    get_models.add(&browse_models);
    let setup = adw::PreferencesGroup::new();
    let engine_entry = navigation_row(
        &gettext("Local Image Engine"),
        Some("applications-engineering-symbolic"),
    );
    engine_entry.set_subtitle_lines(2);
    setup.add(&engine_entry);
    let needs_engine = Engine::find(backend.paths.data_dir()).is_none();
    if needs_engine {
        page.add(&setup);
    }
    page.add(&library);
    page.add(&get_models);
    if !needs_engine {
        page.add(&setup);
    }
    let image_tools = adw::PreferencesGroup::builder()
        .title(gettext("Image Tools"))
        .visible(false)
        .build();
    let upscaler = navigation_row(Upscaler::NAME, None);
    upscaler.set_subtitle(&gettext("Increases image resolution"));
    image_tools.add(&upscaler);
    page.add(&image_tools);

    let (catalog, _, catalog_content) = image_page(&browse_title);
    let available = MODEL_GROUPS
        .iter()
        .map(|models| {
            let group = adw::PreferencesGroup::builder()
                .title(gettext(models.title))
                .visible(
                    !editing
                        || models
                            .recipes
                            .iter()
                            .any(|recipe| recipe.edit != EditMode::None),
                )
                .build();
            let rows = model_list();
            group.add(&rows);
            catalog_content.add(&group);
            rows
        })
        .collect();

    let activity_title = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .css_classes(["heading"])
        .build();
    let activity_progress = gtk::ProgressBar::builder()
        .show_text(true)
        .hexpand(true)
        .build();
    let progress = gtk::Box::new(gtk::Orientation::Vertical, 6);
    progress.set_hexpand(true);
    progress.append(&activity_title);
    progress.append(&activity_progress);
    let cancel_activity = gtk::Button::builder()
        .label(gettext("Cancel"))
        .valign(gtk::Align::Center)
        .build();
    let activity = gtk::Box::builder()
        .spacing(12)
        .margin_start(18)
        .margin_end(18)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    activity.append(&progress);
    activity.append(&cancel_activity);

    let manager = Rc::new(Manager {
        dialog: shell.dialog.downgrade(),
        navigation: shell.navigation.downgrade(),
        toolbar: shell.toolbar.downgrade(),
        toasts: shell.toasts.downgrade(),
        library,
        rows,
        empty,
        browse_models,
        available,
        engine_entry,
        image_tools,
        activity,
        activity_title,
        activity_progress,
        cancel_activity,
        editing,
        select_model: Box::new(select_model),
    });

    let navigation = shell.navigation.downgrade();
    let open_catalog = move || {
        if let Some(navigation) = navigation.upgrade() {
            navigation.push(&catalog);
        }
    };
    let browse = open_catalog.clone();
    manager.browse_models.connect_activated(move |_| browse());
    browse_empty.connect_clicked(move |_| open_catalog());
    let target_ui = Rc::downgrade(ui);
    let target_backend = Rc::downgrade(backend);
    let target_manager = Rc::downgrade(&manager);
    upscaler.connect_activated(move |_| {
        if let (Some(ui), Some(backend), Some(manager)) = (
            target_ui.upgrade(),
            target_backend.upgrade(),
            target_manager.upgrade(),
        ) {
            upscaler_details(&ui, &backend, &manager);
        }
    });
    let refresh_list = {
        let ui = Rc::downgrade(ui);
        let backend = Rc::downgrade(backend);
        let target = Rc::downgrade(&manager);
        move || {
            if let (Some(ui), Some(backend), Some(manager)) =
                (ui.upgrade(), backend.upgrade(), target.upgrade())
            {
                refresh(&ui, &backend, &manager);
            }
        }
    };
    let navigation = shell.navigation.downgrade();
    let dialog = shell.dialog.downgrade();
    let target = Rc::downgrade(backend);
    manager.engine_entry.connect_activated(move |_| {
        if let (Some(navigation), Some(dialog), Some(backend)) =
            (navigation.upgrade(), dialog.upgrade(), target.upgrade())
        {
            managed_engine::push(&navigation, &dialog, &backend, refresh_list.clone());
        }
    });

    let target = Rc::downgrade(backend);
    manager.cancel_activity.connect_clicked(move |button| {
        if let Some(backend) = target.upgrade()
            && let Some(operation) = backend.local_images.model_operation.borrow().as_ref()
        {
            operation.cancel();
            button.set_label(&gettext("Cancelling…"));
            button.set_sensitive(false);
        }
    });
    let ui = Rc::downgrade(ui);
    let backend = Rc::downgrade(backend);
    section.connect_showing(move |_| {
        if let (Some(ui), Some(backend)) = (ui.upgrade(), backend.upgrade()) {
            refresh(&ui, &backend, &manager);
        }
    });
    shell.navigation.push(&section);
}

fn model_list() -> gtk::ListBox {
    gtk::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk::SelectionMode::None)
        .build()
}

fn refresh(ui: &Rc<WindowUi>, backend: &Rc<Backend>, manager: &Rc<Manager>) {
    let data = backend.paths.data_dir();
    let installed_models = Catalog::new(data).list();
    let list = installed_models.as_deref().unwrap_or_default();
    let engine = Engine::find(data);
    let can_manage = engine_action_available(backend);
    let usable = |model: &Model| {
        if manager.editing {
            model.edit != EditMode::None
        } else {
            model.can_generate
        }
    };
    manager.engine_entry.set_sensitive(can_manage);
    manager
        .image_tools
        .set_visible(Upscaler::installed(data).is_some());
    manager.image_tools.set_sensitive(can_manage);
    let version = EnginePackage::installed(data);
    let subtitle = match version {
        Some(package) if engine.as_ref().is_some_and(Engine::is_managed) => {
            gettext_f("Version {version}", &[("version", &package.version)])
        }
        Some(_) => gettext("Repair required"),
        None if engine.is_some() => gettext("Using the system installation"),
        None if EnginePackage::current().is_some() => {
            gettext("Installation required to create images")
        }
        None => Engine::unavailable_message(),
    };
    manager.engine_entry.set_subtitle(&subtitle);

    while let Some(row) = manager.rows.first_child() {
        manager.rows.remove(&row);
    }
    manager.rows.set_visible(!list.is_empty());
    manager.empty.set_visible(list.is_empty());
    manager.browse_models.set_visible(!list.is_empty());
    manager.library.set_title(&if list.is_empty() {
        String::new()
    } else {
        gettext("Installed Models")
    });
    for model in list {
        let row = navigation_row(&model.name, None);
        row.set_title_lines(2);
        row.set_subtitle_lines(2);
        row.set_subtitle(&model_subtitle(model));
        row.set_sensitive(can_manage);
        let target_ui = Rc::downgrade(ui);
        let target_backend = Rc::downgrade(backend);
        let target_manager = Rc::downgrade(manager);
        let details = model.clone();
        row.connect_activated(move |_| {
            if let (Some(ui), Some(backend), Some(manager)) = (
                target_ui.upgrade(),
                target_backend.upgrade(),
                target_manager.upgrade(),
            ) {
                model_details(&ui, &backend, &manager, &details);
            }
        });
        if usable(model) && engine.is_some() {
            let button = gtk::Button::builder()
                .label(gettext("Use"))
                .valign(gtk::Align::Center)
                .build();
            let ui = Rc::downgrade(ui);
            let backend = Rc::downgrade(backend);
            let target = Rc::downgrade(manager);
            let id = model.id.clone();
            button.connect_clicked(move |_| {
                if let (Some(ui), Some(backend), Some(manager)) =
                    (ui.upgrade(), backend.upgrade(), target.upgrade())
                    && engine_action_available(&backend)
                {
                    (manager.select_model)(&ui, &backend, id.clone());
                }
            });
            row.add_suffix(&button);
        }
        manager.rows.append(&row);
    }
    render_available(ui, backend, manager, list, can_manage);
    if let Err(error) = installed_models {
        manager.notify(&crate::i18n::error_message(&error));
    }
}

fn model_subtitle(model: &Model) -> String {
    let capability = model_capability(model.can_generate, model.edit);
    let size = model.files.iter().map(|file| file.bytes).sum();
    format!("{capability} · {}", glib::format_size(size))
}

fn model_capability(can_generate: bool, edit: EditMode) -> String {
    gettext(match (can_generate, edit) {
        (true, EditMode::None) => gettext_noop("Generates images"),
        (true, EditMode::ImageToImage) => gettext_noop("Generates images and creates variations"),
        (true, EditMode::Reference) => gettext_noop("Generates images and edits with instructions"),
        (false, _) => gettext_noop("Edits images"),
    })
}

fn model_info(
    recipe: Option<&Recipe>,
    capability: &str,
    size_title: &str,
    size: u64,
) -> adw::PreferencesGroup {
    let info = adw::PreferencesGroup::builder()
        .title(gettext("About This Model"))
        .build();
    if let Some(recipe) = recipe {
        info.add(&info_row(
            &gettext("Recommended For"),
            &gettext(recipe.description),
        ));
    }
    info.add(&info_row(&gettext("Capabilities"), capability));
    info.add(&info_row(size_title, &glib::format_size(size)));

    if let Some(url) = recipe.and_then(|recipe| recipe.model_card) {
        info.add(&model_card_row(url));
    }
    info
}

fn model_card_row(url: &'static str) -> adw::ActionRow {
    let card = adw::ActionRow::builder()
        .title(gettext("Model Card and License"))
        .activatable(true)
        .build();
    card.add_suffix(&gtk::Image::from_icon_name("moose-globe-symbolic"));
    card.connect_activated(move |row| {
        let window = row.root().and_downcast::<gtk::Window>();
        gtk::UriLauncher::new(url).launch(window.as_ref(), None::<&gio::Cancellable>, |_| {});
    });
    card
}

fn info_row(title: &str, value: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .subtitle(value)
        .use_markup(false)
        .build()
}

fn model_details(ui: &Rc<WindowUi>, backend: &Rc<Backend>, manager: &Rc<Manager>, model: &Model) {
    let Some(navigation) = manager.navigation.upgrade() else {
        return;
    };
    let (section, toolbar, content) = image_page(&model.name);
    content.add(&model_info(
        recipe_for(model),
        &model_capability(model.can_generate, model.edit),
        &gettext("Installed Size"),
        model.files.iter().map(|file| file.bytes).sum(),
    ));
    let files = adw::PreferencesGroup::builder()
        .title(gettext("Model Files"))
        .build();
    for file in &model.files {
        let row = adw::ActionRow::builder()
            .title(file.component.label())
            .subtitle(format!("{} · {}", file.name, glib::format_size(file.bytes)))
            .subtitle_lines(2)
            .use_markup(false)
            .build();
        files.add(&row);
    }
    content.add(&files);
    let remove = gtk::Button::builder()
        .label(gettext("Remove Model…"))
        .halign(gtk::Align::Center)
        .css_classes(["destructive-action", "pill"])
        .build();
    let ui = Rc::downgrade(ui);
    let backend = Rc::downgrade(backend);
    let manager = Rc::downgrade(manager);
    let model = model.clone();
    remove.connect_clicked(move |_| {
        if let (Some(ui), Some(backend), Some(manager)) =
            (ui.upgrade(), backend.upgrade(), manager.upgrade())
        {
            confirm_remove(&ui, &backend, &manager, &model);
        }
    });
    add_image_page_footer(&toolbar, &remove);
    navigation.push(&section);
}

fn catalog_model_details(
    ui: &Rc<WindowUi>,
    backend: &Rc<Backend>,
    manager: &Rc<Manager>,
    recipe: &'static Recipe,
) {
    let Some(navigation) = manager.navigation.upgrade() else {
        return;
    };
    let (section, toolbar, content) = image_page(recipe.name);
    content.add(&model_info(
        Some(recipe),
        &model_capability(true, recipe.edit),
        &gettext("Download Size"),
        recipe.size(),
    ));
    let download = gtk::Button::builder()
        .label(gettext("Download…"))
        .halign(gtk::Align::Center)
        .css_classes(["suggested-action", "pill"])
        .sensitive(engine_action_available(backend))
        .build();
    let ui = Rc::downgrade(ui);
    let backend = Rc::downgrade(backend);
    let manager = Rc::downgrade(manager);
    download.connect_clicked(move |button| {
        if let (Some(ui), Some(backend), Some(manager)) =
            (ui.upgrade(), backend.upgrade(), manager.upgrade())
        {
            confirm_catalog_download(&ui, &backend, &manager, recipe, button);
        }
    });
    add_image_page_footer(&toolbar, &download);
    navigation.push(&section);
}

fn upscaler_details(ui: &Rc<WindowUi>, backend: &Rc<Backend>, manager: &Rc<Manager>) {
    let Some(navigation) = manager.navigation.upgrade() else {
        return;
    };
    let (page, toolbar, content) = image_page(Upscaler::NAME);
    let about = model_info(
        None,
        &gettext("Enlarges existing images by four times per side"),
        &gettext("Installed Size"),
        Upscaler::SIZE,
    );
    about.add(&model_card_row(Upscaler::MODEL_CARD));
    content.add(&about);
    let remove = gtk::Button::builder()
        .label(gettext("Remove Upscaler…"))
        .halign(gtk::Align::Center)
        .css_classes(["destructive-action", "pill"])
        .build();
    let ui = Rc::downgrade(ui);
    let backend = Rc::downgrade(backend);
    let manager = Rc::downgrade(manager);
    remove.connect_clicked(move |button| {
        let question = adw::AlertDialog::new(
            Some(&gettext("Remove Real-ESRGAN?")),
            Some(&gettext(
                "Remove the downloaded upscaler files from this device?",
            )),
        );
        question.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("remove", &gettext("Remove")),
        ]);
        question.set_close_response("cancel");
        question.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        let ui = ui.clone();
        let backend = backend.clone();
        let manager = manager.clone();
        question.connect_response(Some("remove"), move |_, _| {
            if let (Some(ui), Some(backend), Some(manager)) =
                (ui.upgrade(), backend.upgrade(), manager.upgrade())
                && engine_action_available(&backend)
            {
                match Upscaler::remove(backend.paths.data_dir()) {
                    Ok(()) => {
                        if let Some(navigation) = manager.navigation.upgrade() {
                            navigation.pop();
                        }
                        manager.notify(&gettext("Upscaler removed"));
                    }
                    Err(error) => manager.notify(&crate::i18n::error_message(&error)),
                }
                refresh(&ui, &backend, &manager);
            }
        });
        question.present(Some(button));
    });
    add_image_page_footer(&toolbar, &remove);
    navigation.push(&page);
}

fn render_available(
    ui: &Rc<WindowUi>,
    backend: &Rc<Backend>,
    manager: &Rc<Manager>,
    installed: &[Model],
    ready: bool,
) {
    for (group, rows) in MODEL_GROUPS.iter().zip(&manager.available) {
        while let Some(row) = rows.first_child() {
            rows.remove(&row);
        }
        for recipe in group
            .recipes
            .iter()
            .filter(|recipe| !manager.editing || recipe.edit != EditMode::None)
        {
            let row = navigation_row(recipe.name, None);
            row.set_title_lines(2);
            row.set_subtitle_lines(3);
            row.set_sensitive(ready);
            let installed = installed
                .iter()
                .find(|model| recipe.matches(model))
                .cloned();
            let status = if installed.is_some() {
                gettext("Installed")
            } else {
                glib::format_size(recipe.size()).to_string()
            };
            row.set_subtitle(&format!("{} · {status}", gettext(recipe.description)));
            let ui = Rc::downgrade(ui);
            let backend = Rc::downgrade(backend);
            let manager = Rc::downgrade(manager);
            row.connect_activated(move |_| {
                if let (Some(ui), Some(backend), Some(manager)) =
                    (ui.upgrade(), backend.upgrade(), manager.upgrade())
                {
                    if let Some(model) = installed.as_ref() {
                        model_details(&ui, &backend, &manager, model);
                    } else {
                        catalog_model_details(&ui, &backend, &manager, recipe);
                    }
                }
            });
            rows.append(&row);
        }
    }
}

fn confirm_remove(ui: &Rc<WindowUi>, backend: &Rc<Backend>, manager: &Rc<Manager>, model: &Model) {
    if !engine_action_available(backend) {
        manager.notify(&gettext("Finish the active operation first."));
        return;
    }
    let question = adw::AlertDialog::new(
        Some(&gettext("Remove Image Model?")),
        Some(&gettext_f(
            "Remove the downloaded files for {model} from this device?",
            &[("model", &model.name)],
        )),
    );
    question.add_responses(&[
        ("cancel", &gettext("Cancel")),
        ("remove", &gettext("Remove")),
    ]);
    question.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    question.set_close_response("cancel");
    let weak_ui = Rc::downgrade(ui);
    let weak_backend = Rc::downgrade(backend);
    let target = Rc::downgrade(manager);
    let id = model.id.clone();
    question.connect_response(Some("remove"), move |_, _| {
        let (Some(ui), Some(backend), Some(manager)) =
            (weak_ui.upgrade(), weak_backend.upgrade(), target.upgrade())
        else {
            return;
        };
        if !engine_action_available(&backend) {
            return;
        }
        *backend.local_images.model_operation.borrow_mut() = Some(Operation::default());
        let catalog = Catalog::new(backend.paths.data_dir());
        let id = id.clone();
        let task = backend
            .runtime
            .spawn(async move { catalog.remove(&id).await });
        manager.set_busy(true);
        glib::spawn_future_local(async move {
            let result = task
                .await
                .unwrap_or_else(|_| Err(error(gettext("Model removal was interrupted."))));
            backend.local_images.model_operation.borrow_mut().take();
            manager.set_busy(false);
            match result {
                Ok(()) => {
                    if let Some(navigation) = manager.navigation.upgrade() {
                        navigation.pop();
                    }
                    manager.notify(&gettext("Model removed"));
                }
                Err(error) => manager.notify(&crate::i18n::error_message(&error)),
            }
            refresh(&ui, &backend, &manager);
        });
    });
    question.present(manager.navigation.upgrade().as_ref());
}

fn confirm_catalog_download(
    ui: &Rc<WindowUi>,
    backend: &Rc<Backend>,
    manager: &Rc<Manager>,
    recipe: &'static Recipe,
    button: &gtk::Button,
) {
    if !engine_action_available(backend) {
        return;
    }
    let title = gettext_f("Download {model}?", &[("model", recipe.name)]);
    let size = glib::format_size(recipe.size());
    let body = gettext_f(
        "This model requires a {size} download and will be stored on this device.",
        &[("size", size.as_str())],
    );
    let question = adw::AlertDialog::new(Some(&title), Some(&body));
    question.add_responses(&[
        ("cancel", &gettext("Cancel")),
        ("install", &gettext("Download and Install")),
    ]);
    question.set_close_response("cancel");
    question.set_default_response(Some("cancel"));
    question.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    let weak_ui = Rc::downgrade(ui);
    let weak_backend = Rc::downgrade(backend);
    let weak_manager = Rc::downgrade(manager);
    let button = button.downgrade();
    question.connect_response(Some("install"), move |_, _| {
        if let (Some(ui), Some(backend), Some(manager), Some(button)) = (
            weak_ui.upgrade(),
            weak_backend.upgrade(),
            weak_manager.upgrade(),
            button.upgrade(),
        ) && engine_action_available(&backend)
        {
            start_download(&ui, &backend, &manager, recipe, button);
        }
    });
    question.present(manager.navigation.upgrade().as_ref());
}

fn start_manager_activity(
    ui: &Rc<WindowUi>,
    backend: &Rc<Backend>,
    manager: &Rc<Manager>,
    message: &str,
) -> Operation {
    let operation = Operation::default();
    *backend.local_images.model_operation.borrow_mut() = Some(operation.clone());
    manager.set_busy(true);
    manager.cancel_activity.set_sensitive(true);
    manager.cancel_activity.set_label(&gettext("Cancel"));
    manager.activity_title.set_label(message);
    manager.activity_progress.set_fraction(0.0);
    manager
        .activity_progress
        .set_text(Some(&gettext("Connecting…")));
    if let Some(toolbar) = manager.toolbar.upgrade() {
        toolbar.add_bottom_bar(&manager.activity);
    }
    refresh(ui, backend, manager);
    manager.cancel_activity.grab_focus();
    operation
}

fn finish_manager_activity(ui: &Rc<WindowUi>, backend: &Rc<Backend>, manager: &Rc<Manager>) {
    backend.local_images.model_operation.borrow_mut().take();
    manager.set_busy(false);
    if let Some(toolbar) = manager.toolbar.upgrade() {
        toolbar.remove(&manager.activity);
    }
    refresh(ui, backend, manager);
}

fn start_download(
    ui: &Rc<WindowUi>,
    backend: &Rc<Backend>,
    manager: &Rc<Manager>,
    recipe: &'static Recipe,
    button: gtk::Button,
) {
    button.set_sensitive(false);
    let title = gettext_f("Downloading {model}", &[("model", recipe.name)]);
    let operation = start_manager_activity(ui, backend, manager, &title);
    let (progress, status) = tokio::sync::watch::channel(0_u64);
    let catalog = Catalog::new(backend.paths.data_dir());
    let worker = operation.clone();
    let task = backend.runtime.spawn(async move {
        catalog
            .install(recipe, &worker, move |downloaded, _| {
                progress.send_replace(downloaded);
            })
            .await
    });
    let bar = manager.activity_progress.clone();
    let size = recipe.size();
    let timer = glib::timeout_add_local(Duration::from_millis(120), move || {
        let downloaded = *status.borrow();
        if downloaded == 0 {
            bar.pulse();
        } else {
            bar.set_fraction((downloaded as f64 / size as f64).min(1.0));
            bar.set_text(Some(&format!(
                "{} / {}",
                glib::format_size(downloaded),
                glib::format_size(size)
            )));
        }
        glib::ControlFlow::Continue
    });
    let ui = Rc::clone(ui);
    let backend = Rc::clone(backend);
    let manager = Rc::clone(manager);
    glib::spawn_future_local(async move {
        let result = task
            .await
            .unwrap_or_else(|_| Err(error(gettext("Installation was interrupted."))));
        timer.remove();
        finish_manager_activity(&ui, &backend, &manager);
        match result {
            Ok(()) => {
                if let Some(navigation) = manager.navigation.upgrade() {
                    navigation.pop();
                }
                manager.notify(&gettext("Model installed"));
            }
            Err(_) if operation.is_cancelled() => {
                button.set_sensitive(true);
                manager.notify(&gettext("Installation cancelled"))
            }
            Err(error) => {
                button.set_sensitive(true);
                manager.notify(&crate::i18n::error_message(&error));
            }
        }
    });
}
