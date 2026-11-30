use crate::local_images::Upscaler;

use super::*;

pub(super) fn request(ui: &Rc<WindowUi>, backend: &Rc<Backend>, id: &str) -> Result<()> {
    let engine = available_engine(backend)?;
    let asset = backend.conversation_repository.asset(id)?;
    if asset.kind != "image" {
        return Ok(());
    }
    if Upscaler::installed(backend.paths.data_dir()).is_some() {
        return start(ui, backend, &asset, engine);
    }

    let body = gettext_f(
        "Download {size} to increase the resolution of images on this device.",
        &[("size", &glib::format_size(Upscaler::SIZE))],
    );
    let question = adw::AlertDialog::new(Some(&gettext("Download Real-ESRGAN?")), Some(&body));
    question.add_responses(&[
        ("cancel", &gettext("Cancel")),
        ("download", &gettext("Download and Upscale")),
    ]);
    question.set_close_response("cancel");
    question.set_default_response(Some("cancel"));
    question.set_response_appearance("download", adw::ResponseAppearance::Suggested);
    let target = Rc::downgrade(ui);
    let source = Rc::downgrade(backend);
    question.connect_response(Some("download"), move |_, _| {
        if let (Some(ui), Some(backend)) = (target.upgrade(), source.upgrade())
            && let Err(error) =
                available_engine(&backend).and_then(|engine| start(&ui, &backend, &asset, engine))
        {
            toast(&ui, &crate::i18n::error_message(&error));
        }
    });
    question.present(Some(&ui.window));
    Ok(())
}

fn available_engine(backend: &Backend) -> Result<Engine> {
    if !engine_action_available(backend) {
        return Err(error(gettext("Finish the active operation first.")));
    }
    Engine::find(backend.paths.data_dir()).ok_or_else(|| error(Engine::unavailable_message()))
}

fn start(ui: &Rc<WindowUi>, backend: &Rc<Backend>, asset: &Asset, engine: Engine) -> Result<()> {
    let data = backend.paths.data_dir().to_path_buf();
    let source = backend.conversation_repository.asset_bytes(&asset.id)?;
    let cache = backend.paths.cache_dir().join("image-work");
    let name = std::path::Path::new(&asset.name)
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("image");
    let name = format!("{name}-4x.png");
    let operation = Operation::default();
    *backend.local_images.model_operation.borrow_mut() = Some(operation.clone());
    sync_controls(ui, backend);

    let pending_download = Upscaler::installed(&data).is_none().then_some(0_u64);
    let (progress, status) = tokio::sync::watch::channel(pending_download);
    let worker = operation.clone();
    let task = backend.runtime.spawn(async move {
        let weights = Upscaler::install(&data, &worker, |bytes| {
            progress.send_replace(Some(bytes));
        })
        .await?;
        progress.send_replace(None);
        tokio::task::spawn_blocking(move || engine.upscale(&cache, &weights, source, &worker))
            .await
            .unwrap_or_else(|_| Err(error(gettext("Upscaling was interrupted."))))
    });

    let label = gtk::Label::builder().wrap(true).build();
    let bar = gtk::ProgressBar::new();
    let cancel = gtk::Button::builder()
        .label(gettext("Cancel"))
        .halign(gtk::Align::Center)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(14)
        .margin_top(20)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();
    content.append(&label);
    content.append(&bar);
    content.append(&cancel);
    let toolbar = adw::ToolbarView::builder().content(&content).build();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    let dialog = adw::Dialog::builder()
        .title(gettext("Increase Resolution"))
        .can_close(false)
        .content_width(380)
        .child(&toolbar)
        .build();
    let update = move || {
        if let Some(bytes) = *status.borrow() {
            label.set_label(&gettext("Downloading Real-ESRGAN…"));
            bar.set_fraction((bytes as f64 / Upscaler::SIZE as f64).min(1.0));
            bar.set_show_text(true);
            bar.set_text(Some(&format!(
                "{} / {}",
                glib::format_size(bytes),
                glib::format_size(Upscaler::SIZE)
            )));
        } else {
            label.set_label(&gettext("Increasing image resolution…"));
            bar.set_show_text(false);
            bar.pulse();
        }
    };
    update();
    let timer = glib::timeout_add_local(Duration::from_millis(120), move || {
        update();
        glib::ControlFlow::Continue
    });
    let cancel_operation = operation.clone();
    cancel.connect_clicked(move |button| {
        cancel_operation.cancel();
        button.set_label(&gettext("Cancelling…"));
        button.set_sensitive(false);
    });
    dialog.present(Some(&ui.window));

    let ui = Rc::downgrade(ui);
    let backend = Rc::clone(backend);
    glib::spawn_future_local(async move {
        let result = task
            .await
            .unwrap_or_else(|_| Err(error(gettext("Upscaling was interrupted."))));
        timer.remove();
        backend.local_images.model_operation.borrow_mut().take();
        dialog.force_close();
        let Some(ui) = ui.upgrade() else {
            return;
        };
        sync_controls(&ui, &backend);
        if operation.is_cancelled() {
            return;
        }
        match result {
            Ok(image) => {
                let picker = gtk::FileDialog::builder()
                    .title(gettext("Save Upscaled Image"))
                    .initial_name(name)
                    .build();
                if let Ok(file) = picker.save_future(Some(&ui.window)).await {
                    let source = gio::File::for_path(image.path());
                    let (copy, _) = source.copy_future(
                        &file,
                        gio::FileCopyFlags::OVERWRITE,
                        glib::Priority::DEFAULT,
                    );
                    match copy.await {
                        Ok(()) => toast(&ui, &gettext("Image saved")),
                        Err(error) => toast(&ui, &error.to_string()),
                    }
                }
            }
            Err(error) => toast(&ui, &crate::i18n::error_message(&error)),
        }
    });
    Ok(())
}
