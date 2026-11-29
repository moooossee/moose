use crate::local_images::EngineProgress;

use super::super::managed_runtime::{RuntimePanel, set_runtime_summary};
use super::*;

struct Controls {
    panel: RuntimePanel,
    page: glib::WeakRef<adw::NavigationPage>,
    dialog: glib::WeakRef<adw::Dialog>,
    repair: adw::ActionRow,
    remove: adw::ActionRow,
    actions: adw::PreferencesGroup,
    on_change: Box<dyn Fn()>,
}

pub(super) fn push(
    navigation: &adw::NavigationView,
    dialog: &adw::Dialog,
    backend: &Rc<Backend>,
    on_change: impl Fn() + 'static,
) {
    if !engine_action_available(backend) {
        return;
    }
    let panel = RuntimePanel::new(
        "Stable Diffusion",
        &gettext("Your local AI engine, managed by Moose."),
        &gettext("Your image models and chats are kept."),
        None,
        true,
    );
    let page = adw::NavigationPage::new(&panel.setup.toolbar, &gettext("Managed Stable Diffusion"));
    let actions = adw::PreferencesGroup::new();
    let repair = navigation_row(
        &gettext("Repair Installation"),
        Some("emblem-system-symbolic"),
    );
    let remove = navigation_row(&gettext("Remove Engine…"), Some("user-trash-symbolic"));
    actions.add(&repair);
    actions.add(&remove);
    panel.setup.content.append(&actions);

    let controls = Rc::new(Controls {
        panel,
        page: page.downgrade(),
        dialog: dialog.downgrade(),
        repair,
        remove,
        actions,
        on_change: Box::new(on_change),
    });
    let bind = |action: fn(&Rc<Controls>, &Rc<Backend>)| {
        let controls = Rc::downgrade(&controls);
        let backend = Rc::downgrade(backend);
        move || {
            if let (Some(controls), Some(backend)) = (controls.upgrade(), backend.upgrade()) {
                action(&controls, &backend);
            }
        }
    };
    let update = bind(offer_install);
    controls.panel.update.connect_clicked(move |_| update());
    let check = bind(check_updates);
    controls.panel.check.connect_clicked(move |_| check());
    let repair = bind(|controls, backend| {
        if let Some(package) = EnginePackage::installed(backend.paths.data_dir()) {
            confirm_install(controls, backend, package, true);
        }
    });
    controls.repair.connect_activated(move |_| repair());
    let remove = bind(confirm_remove);
    controls.remove.connect_activated(move |_| remove());
    let cancel = bind(|controls, backend| {
        if let Some(operation) = backend.local_images.model_operation.borrow().as_ref() {
            operation.cancel();
            controls.panel.cancel.set_sensitive(false);
            set_runtime_summary(&controls.panel.summary, &gettext("Cancelling…"), "warning");
        }
    });
    controls.panel.cancel.connect_clicked(move |_| cancel());

    let backend = Rc::downgrade(backend);
    page.connect_showing(move |_| {
        if let Some(backend) = backend.upgrade() {
            update_controls(&controls, &backend);
        }
    });
    navigation.push(&page);
}

fn available_package(backend: &Backend) -> Option<EnginePackage> {
    backend
        .local_images
        .engine_candidate
        .borrow()
        .clone()
        .or_else(EnginePackage::current)
}

fn update_controls(controls: &Controls, backend: &Backend) {
    let data = backend.paths.data_dir();
    let installed = EnginePackage::installed(data);
    let available = available_package(backend);
    let ready = EnginePackage::active(data).is_some();
    let system_engine = installed.is_none() && Engine::find(data).is_some();
    let update = available.as_ref().is_some_and(|candidate| {
        installed
            .as_ref()
            .is_some_and(|current| candidate.is_newer_than(current))
    });
    let can_install = available.is_some() && installed.is_none() && !system_engine;
    let can_repair = installed.is_some() && !ready;
    let panel = &controls.panel;
    let last_checked = backend.local_images.engine_last_checked.borrow();
    panel
        .last_checked
        .set_label(last_checked.as_deref().unwrap_or(""));
    panel.last_checked.set_visible(last_checked.is_some());
    let not_installed = gettext("Not installed");
    panel.installed.set_label(&match &installed {
        Some(package) => package.version.clone(),
        None if system_engine => gettext("System installation"),
        None => not_installed.clone(),
    });
    let greatest = available
        .as_ref()
        .filter(|candidate| {
            installed
                .as_ref()
                .is_none_or(|current| candidate.is_newer_than(current))
        })
        .or(installed.as_ref());
    panel.available.set_label(
        &greatest.map_or_else(|| gettext("Unavailable"), |package| package.version.clone()),
    );
    panel.update.set_label(&gettext(if update {
        gettext_noop("Update Stable Diffusion")
    } else if can_repair {
        gettext_noop("Repair Stable Diffusion")
    } else {
        gettext_noop("Install Stable Diffusion")
    }));
    panel
        .primary
        .set_visible(can_install || can_repair || update);
    panel.update.set_sensitive(true);
    panel.check.set_visible(available.is_some());
    panel.check.set_sensitive(true);
    controls.actions.set_visible(installed.is_some());
    controls.repair.set_sensitive(true);
    controls.remove.set_sensitive(true);
    if let Some(package) = &installed {
        controls.repair.set_subtitle(&gettext_f(
            "Reinstall {repair_version} and keep your data",
            &[("repair_version", &package.version)],
        ));
    }
    let (summary, style) = if update {
        (gettext("Update available"), "accent")
    } else if can_repair {
        (gettext("Repair required"), "warning")
    } else if ready {
        (gettext("Installed"), "success")
    } else if system_engine {
        (gettext("Using the system installation"), "success")
    } else if available.is_none() {
        (Engine::unavailable_message(), "warning")
    } else {
        (not_installed, "dim-label")
    };
    set_runtime_summary(&panel.summary, &summary, style);
}

fn offer_install(controls: &Rc<Controls>, backend: &Rc<Backend>) {
    let data = backend.paths.data_dir();
    let installed = EnginePackage::installed(data);
    let candidate = available_package(backend);
    if let Some(candidate) = candidate.filter(|candidate| {
        installed
            .as_ref()
            .is_none_or(|current| candidate.is_newer_than(current))
    }) {
        if installed.is_some() || Engine::find(data).is_none() {
            confirm_install(controls, backend, candidate, false);
        }
    } else if EnginePackage::active(data).is_none()
        && let Some(installed) = installed
    {
        confirm_install(controls, backend, installed, true);
    }
}

fn confirm_install(
    controls: &Rc<Controls>,
    backend: &Rc<Backend>,
    package: EnginePackage,
    reinstall: bool,
) {
    if !engine_action_available(backend) {
        return;
    }
    let updating = EnginePackage::installed(backend.paths.data_dir()).is_some();
    let title = gettext(if reinstall {
        gettext_noop("Reinstall Stable Diffusion?")
    } else if updating {
        gettext_noop("Update Stable Diffusion?")
    } else {
        gettext_noop("Install Stable Diffusion?")
    });
    let size = glib::format_size(package.bytes);
    let body = match package.installed_bytes {
        Some(bytes) => gettext_f(
            "Download {version} from GitHub ({download_size}). The engine uses {installed_size} once installed.",
            &[
                ("version", &package.version),
                ("download_size", size.as_str()),
                ("installed_size", glib::format_size(bytes).as_str()),
            ],
        ),
        None => gettext_f(
            "Download {version} from GitHub ({download_size}).",
            &[
                ("version", &package.version),
                ("download_size", size.as_str()),
            ],
        ),
    };
    let dialog = adw::AlertDialog::new(Some(&title), Some(&body));
    dialog.add_responses(&[
        ("cancel", &gettext("Cancel")),
        ("install", &gettext("Download and Install")),
    ]);
    dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    dialog.set_close_response("cancel");
    dialog.set_default_response(Some("cancel"));
    let target = Rc::downgrade(controls);
    let backend = Rc::downgrade(backend);
    dialog.connect_response(Some("install"), move |_, _| {
        if let (Some(controls), Some(backend)) = (target.upgrade(), backend.upgrade()) {
            install(&controls, &backend, package.clone(), reinstall);
        }
    });
    if let Some(parent) = controls.page.upgrade() {
        dialog.present(Some(&parent));
    }
}

fn begin(controls: &Controls, backend: &Backend) -> Option<Operation> {
    if !engine_action_available(backend) {
        return None;
    }
    let page = controls.page.upgrade()?;
    let dialog = controls.dialog.upgrade()?;
    let operation = Operation::default();
    *backend.local_images.model_operation.borrow_mut() = Some(operation.clone());
    let panel = &controls.panel;
    page.set_can_pop(false);
    dialog.set_can_close(false);
    panel.check.set_sensitive(false);
    panel.update.set_sensitive(false);
    panel.cancel.set_sensitive(true);
    panel.status.remove_css_class("error");
    panel.status.remove_css_class("success");
    panel.status.remove_css_class("dim-label");
    controls.repair.set_sensitive(false);
    controls.remove.set_sensitive(false);
    (controls.on_change)();
    Some(operation)
}

fn finish(controls: &Controls, backend: &Backend) {
    backend.local_images.model_operation.borrow_mut().take();
    let panel = &controls.panel;
    if let Some(page) = controls.page.upgrade() {
        page.set_can_pop(true);
    }
    if let Some(dialog) = controls.dialog.upgrade() {
        dialog.set_can_close(true);
    }
    panel.activity.set_visible(false);
    panel.cancel.set_visible(false);
    panel.progress.set_visible(false);
    panel.check_spinner.stop();
    panel.check_spinner.set_visible(false);
    panel.check_label.set_label(&gettext("Check for Updates"));
    update_controls(controls, backend);
    (controls.on_change)();
}

fn feedback(controls: &Controls, summary: &str, message: &str, style: &str) {
    let panel = &controls.panel;
    set_runtime_summary(&panel.summary, summary, style);
    panel.status.set_visible(true);
    panel.status.set_label(message);
    panel.status.add_css_class(style);
    panel.activity.set_visible(true);
}

fn check_updates(controls: &Rc<Controls>, backend: &Rc<Backend>) {
    let Some(operation) = begin(controls, backend) else {
        return;
    };
    let panel = &controls.panel;
    panel
        .check_label
        .set_label(&gettext("Checking for Updates…"));
    panel.check_spinner.set_visible(true);
    panel.check_spinner.start();
    panel.activity.set_visible(true);
    panel.progress.set_visible(false);
    panel.status.set_visible(false);
    panel.cancel.set_visible(true);
    set_runtime_summary(&panel.summary, &gettext("Checking for updates"), "accent");
    let worker = operation.clone();
    let task = backend
        .runtime
        .spawn(async move { EnginePackage::latest(&worker).await });
    let controls = Rc::clone(controls);
    let backend = Rc::clone(backend);
    glib::spawn_future_local(async move {
        let result = task
            .await
            .unwrap_or_else(|_| Err(error(gettext("The update check was interrupted."))));
        let outcome = match result {
            Ok(Some(package)) => {
                if available_package(&backend)
                    .as_ref()
                    .is_none_or(|current| package.is_newer_than(current))
                {
                    *backend.local_images.engine_candidate.borrow_mut() = Some(package);
                }
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(error) => Err(error),
        };
        finish(&controls, &backend);
        if operation.is_cancelled() {
            return;
        }
        match outcome {
            Ok(found) => {
                let panel = &controls.panel;
                if let Ok(now) = glib::DateTime::now_local()
                    && let Ok(timestamp) = now.format("%x %X")
                {
                    let text = gettext_f(
                        "Last checked: {timestamp}",
                        &[("timestamp", timestamp.as_str())],
                    );
                    panel.last_checked.set_label(&text);
                    panel.last_checked.set_visible(true);
                    *backend.local_images.engine_last_checked.borrow_mut() = Some(text);
                }
                if !found {
                    feedback(
                        &controls,
                        &gettext("No compatible release found"),
                        &gettext(
                            "The engine package already available in Moose can still be used.",
                        ),
                        "dim-label",
                    );
                } else if let Some(current) = EnginePackage::active(backend.paths.data_dir())
                    && available_package(&backend)
                        .as_ref()
                        .is_some_and(|candidate| !candidate.is_newer_than(&current))
                {
                    set_runtime_summary(&panel.summary, &gettext("Up to date"), "success");
                }
            }
            Err(error) => feedback(
                &controls,
                &gettext("Update check failed"),
                &crate::i18n::error_message(&error),
                "error",
            ),
        }
    });
}

fn install(
    controls: &Rc<Controls>,
    backend: &Rc<Backend>,
    package: EnginePackage,
    reinstall: bool,
) {
    let Some(operation) = begin(controls, backend) else {
        return;
    };
    let panel = &controls.panel;
    panel.progress.set_fraction(0.0);
    panel.progress.set_visible(true);
    panel.status.set_label(&gettext("Connecting…"));
    panel.status.set_visible(true);
    panel.cancel.set_visible(true);
    panel.activity.set_visible(true);
    set_runtime_summary(
        &panel.summary,
        &gettext("Installing Stable Diffusion"),
        "accent",
    );

    let size = package.bytes;
    let path = backend.paths.data_dir().to_owned();
    let worker = operation.clone();
    let (progress, status) = tokio::sync::watch::channel(EngineProgress::Downloading(0));
    let task = backend.runtime.spawn(async move {
        package
            .install(&path, &worker, reinstall, move |phase| {
                progress.send_replace(phase);
            })
            .await
    });
    let bar = panel.progress.clone();
    let label = panel.status.clone();
    let timer = glib::timeout_add_local(Duration::from_millis(120), move || {
        let text = match *status.borrow() {
            EngineProgress::Downloading(0) => {
                bar.pulse();
                gettext("Connecting…")
            }
            EngineProgress::Downloading(downloaded) => {
                bar.set_fraction((downloaded as f64 / size as f64).min(1.0));
                gettext_f(
                    "Downloading · {arg1} of {arg2}",
                    &[
                        ("arg1", glib::format_size(downloaded).as_str()),
                        ("arg2", glib::format_size(size).as_str()),
                    ],
                )
            }
            EngineProgress::Preparing => {
                bar.pulse();
                gettext("Preparing the image engine…")
            }
            EngineProgress::Checking => {
                bar.pulse();
                gettext("Checking device compatibility…")
            }
        };
        label.set_label(&text);
        glib::ControlFlow::Continue
    });
    let controls = Rc::clone(controls);
    let backend = Rc::clone(backend);
    glib::spawn_future_local(async move {
        let result = task
            .await
            .unwrap_or_else(|_| Err(error(gettext("Image engine installation was interrupted."))));
        timer.remove();
        finish(&controls, &backend);
        match result {
            Ok(()) => feedback(
                &controls,
                &gettext("Ready to use"),
                &gettext("Stable Diffusion is ready. Your image models are kept."),
                "success",
            ),
            Err(_) if operation.is_cancelled() => set_runtime_summary(
                &controls.panel.summary,
                &gettext("Installation cancelled"),
                "dim-label",
            ),
            Err(error) => feedback(
                &controls,
                &gettext("Installation failed"),
                &crate::i18n::error_message(&error),
                "error",
            ),
        }
    });
}

fn confirm_remove(controls: &Rc<Controls>, backend: &Rc<Backend>) {
    if !engine_action_available(backend) {
        return;
    }
    let Some(package) = EnginePackage::installed(backend.paths.data_dir()) else {
        return;
    };
    let dialog = adw::AlertDialog::new(
        Some(&gettext("Remove Local Image Engine?")),
        Some(&gettext(
            "Remove the downloaded engine from this device? Installed image models will be kept.",
        )),
    );
    dialog.add_responses(&[
        ("cancel", &gettext("Cancel")),
        ("remove", &gettext("Remove")),
    ]);
    dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    dialog.set_default_response(Some("cancel"));
    let target = Rc::downgrade(controls);
    let backend = Rc::downgrade(backend);
    dialog.connect_response(Some("remove"), move |_, _| {
        let (Some(controls), Some(backend)) = (target.upgrade(), backend.upgrade()) else {
            return;
        };
        if begin(&controls, &backend).is_none() {
            return;
        }
        controls.panel.activity.set_visible(false);
        set_runtime_summary(
            &controls.panel.summary,
            &gettext("Removing Stable Diffusion"),
            "accent",
        );
        let package = package.clone();
        let path = backend.paths.data_dir().to_owned();
        let task = backend
            .runtime
            .spawn_blocking(move || package.remove(&path));
        glib::spawn_future_local(async move {
            let result = task
                .await
                .unwrap_or_else(|_| Err(error(gettext("Image engine removal was interrupted."))));
            finish(&controls, &backend);
            match result {
                Ok(()) => feedback(
                    &controls,
                    &gettext("Not installed"),
                    &gettext("Your image models are kept."),
                    "dim-label",
                ),
                Err(error) => feedback(
                    &controls,
                    &gettext("Removal failed"),
                    &crate::i18n::error_message(&error),
                    "error",
                ),
            }
        });
    });
    if let Some(parent) = controls.page.upgrade() {
        dialog.present(Some(&parent));
    }
}
