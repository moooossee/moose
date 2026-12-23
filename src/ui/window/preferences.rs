use crate::i18n::gettext;

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use gtk::{Align, Orientation};

use crate::providers::{
    MANAGED_OLLAMA_DEFAULT_PORT, ProviderKind, ProviderUpdate, managed_ollama_base_url,
    managed_ollama_port_from_base_url, validate_managed_ollama_port,
};

use super::{
    Backend, WindowUi, active_provider, managed_acceleration_label, managed_gpu_enabled,
    provider_change_is_blocked, provider_connection, refresh_models, save_managed_gpu_acceleration,
    show_error, update_provider_summary, widgets,
};

mod shortcuts;

pub(super) fn dialog(
    parent: &adw::ApplicationWindow,
    ui: &Rc<WindowUi>,
    backend: &Rc<Backend>,
) -> adw::PreferencesDialog {
    let dialog = adw::PreferencesDialog::builder()
        .title(gettext("Preferences"))
        .search_enabled(false)
        .build();

    let provider = active_provider(backend);
    let provider_name = provider
        .as_ref()
        .map(|provider| provider.name.as_str())
        .unwrap_or("");
    let provider_url = provider
        .as_ref()
        .map(|provider| provider.base_url.as_str())
        .unwrap_or("");
    let managed_port = provider
        .as_ref()
        .filter(|provider| provider.is_managed)
        .and_then(|provider| managed_ollama_port_from_base_url(&provider.base_url).ok())
        .unwrap_or(MANAGED_OLLAMA_DEFAULT_PORT);
    let provider_is_managed = provider
        .as_ref()
        .is_some_and(|provider| provider.is_managed);
    let provider_page = adw::PreferencesPage::builder()
        .title(gettext("Provider"))
        .icon_name("network-server-symbolic")
        .build();
    let provider_group = adw::PreferencesGroup::builder()
        .title(gettext("Active Provider"))
        .build();
    let name_row = adw::EntryRow::builder()
        .title(gettext("Name"))
        .text(provider_name)
        .build();
    let url_row = adw::EntryRow::builder()
        .title(gettext("Base URL"))
        .text(provider_url)
        .build();
    if provider_is_managed || provider.as_ref().is_some_and(|p| p.kind.requires_key()) {
        url_row.set_editable(false);
    }
    let port_row = provider_is_managed.then(|| {
        adw::EntryRow::builder()
            .title(gettext("Managed Port"))
            .text(managed_port.to_string())
            .build()
    });
    let action_box = gtk::Box::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .halign(Align::End)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    let save_button = widgets::icon_button("document-save-symbolic", &gettext("Save Provider"));
    let add_button = widgets::icon_button("list-add-symbolic", &gettext("Add Provider"));
    let delete_button = widgets::icon_button("user-trash-symbolic", &gettext("Delete Provider"));

    delete_button.add_css_class("destructive-action");
    save_button.set_sensitive(provider.is_some());
    delete_button.set_sensitive(provider.is_some());
    action_box.append(&add_button);
    action_box.append(&delete_button);
    action_box.append(&save_button);
    if provider_is_managed {
        provider_group.add(
            &adw::ActionRow::builder()
                .title(gettext("Managed by Moose"))
                .subtitle(gettext("Local sandbox service"))
                .build(),
        );
    }
    provider_group.add(&name_row);
    if let Some(port_row) = port_row.as_ref() {
        provider_group.add(port_row);
    }
    provider_group.add(&url_row);
    let certificate = provider
        .as_ref()
        .filter(|provider| provider.kind == ProviderKind::Ollama && !provider.is_managed)
        .map(|provider| {
            let controls = provider_connection::CertificateControls::new(
                &url_row,
                ProviderKind::Ollama,
                provider.ca_certificate.clone(),
                || {},
            );
            provider_group.add(&controls.row);
            controls
        });
    provider_group.add(&action_box);
    provider_page.add(&provider_group);
    if let Some(provider) = provider.as_ref()
        && let Some(config) = &provider.custom_config
    {
        let custom_group = adw::PreferencesGroup::builder()
            .title(gettext("Custom Connection"))
            .description(gettext(
                "Configure the server, authentication and model IDs.",
            ))
            .build();
        let row = adw::ActionRow::builder()
            .title(gettext("API Format"))
            .subtitle(gettext(config.protocol.label()))
            .build();
        let configure = gtk::Button::with_label(&gettext("Configure Provider"));
        configure.set_valign(Align::Center);
        row.add_suffix(&configure);
        row.set_activatable_widget(Some(&configure));
        custom_group.add(&row);
        provider_page.add(&custom_group);
        let target_ui = Rc::clone(ui);
        let target_backend = Rc::clone(backend);
        let target_dialog = dialog.downgrade();
        let id = provider.id.clone();
        configure.connect_clicked(move |_| {
            if provider_change_is_blocked(&target_ui, &target_backend) {
                return;
            }
            match target_backend.repository.get(&id) {
                Ok(Some(provider)) => {
                    if let Some(dialog) = target_dialog.upgrade() {
                        dialog.close();
                    }
                    super::cloud_setup::edit_custom(&target_ui, &target_backend, provider);
                }
                Ok(None) => target_ui.toast_overlay.add_toast(adw::Toast::new(&gettext(
                    "This provider is no longer available",
                ))),
                Err(error) => show_error(
                    &target_ui.window,
                    &gettext("Provider could not be loaded"),
                    &error,
                ),
            }
        });
    }
    if let Some(provider) = provider.as_ref().filter(|p| p.requires_key()) {
        let key_group = adw::PreferencesGroup::builder()
            .title(gettext("Credentials"))
            .description(gettext(
                "API keys are protected by the desktop keyring and excluded from exports.",
            ))
            .build();
        let row = adw::ActionRow::builder()
            .title(gettext("API Key"))
            .subtitle(gettext("Add, replace or remove the saved key"))
            .build();
        let button = gtk::Button::with_label(&gettext("Manage Key"));
        button.set_valign(Align::Center);
        row.add_suffix(&button);
        key_group.add(&row);
        provider_page.add(&key_group);
        let provider_id = provider.id.clone();
        let target_ui = Rc::clone(ui);
        let target_backend = Rc::clone(backend);
        button.connect_clicked(move |_| match target_backend.repository.get(&provider_id) {
            Ok(Some(provider)) => {
                super::cloud_setup::edit_key(&target_ui, &target_backend, provider)
            }
            Ok(None) => target_ui.toast_overlay.add_toast(adw::Toast::new(&gettext(
                "This provider is no longer available",
            ))),
            Err(error) => show_error(
                &target_ui.window,
                &gettext("Provider could not be loaded"),
                &error,
            ),
        });
    }

    let managed_gpu_switch = provider_is_managed.then(|| {
        let managed_group = adw::PreferencesGroup::builder()
            .title(gettext("Managed Hardware"))
            .description(gettext(
                "Moose asks managed Ollama to use local GPU acceleration when available.",
            ))
            .build();
        let gpu_row = adw::ActionRow::builder()
            .title(gettext("GPU Acceleration"))
            .subtitle(gettext("Attempts GPU acceleration when supported."))
            .subtitle_lines(2)
            .build();
        let gpu_switch = gtk::Switch::builder()
            .active(managed_gpu_enabled(backend))
            .valign(Align::Center)
            .build();
        gpu_row.add_suffix(&gpu_switch);
        gpu_row.set_activatable_widget(Some(&gpu_switch));
        managed_group.add(&gpu_row);
        managed_group.add(
            &adw::ActionRow::builder()
                .title(gettext("Current Acceleration"))
                .subtitle(gettext(managed_acceleration_label(backend)))
                .build(),
        );
        provider_page.add(&managed_group);
        gpu_switch
    });

    let privacy_page = adw::PreferencesPage::builder()
        .title(gettext("Privacy"))
        .icon_name("changes-prevent-symbolic")
        .build();
    let privacy_group = adw::PreferencesGroup::builder()
        .title(gettext("Local Data"))
        .build();
    privacy_group.add(
        &adw::ActionRow::builder()
            .title(gettext("Telemetry"))
            .subtitle(gettext("Disabled"))
            .build(),
    );
    privacy_group.add(
        &adw::ActionRow::builder()
            .title(gettext("Conversation Storage"))
            .subtitle(gettext("Local application data"))
            .build(),
    );
    privacy_page.add(&privacy_group);
    privacy_page.add(&super::privacy::settings_group(ui, backend));
    let sharing_group = Rc::new(RefCell::new(None));
    match super::privacy::sharing_group(ui, backend) {
        Ok(group) => {
            privacy_page.add(&group);
            *sharing_group.borrow_mut() = Some(group);
        }
        Err(error) => show_error(
            parent,
            &gettext("Sharing permissions could not be loaded"),
            &error,
        ),
    }

    let shortcuts_page = shortcuts::build(&dialog, ui, backend);

    dialog.add(&provider_page);
    dialog.add(&super::managed_runtime::preferences_page(
        &dialog, ui, backend,
    ));
    dialog.add(&shortcuts_page);
    dialog.add(&super::web_tools::preferences_page(&dialog, ui, backend));
    dialog.add(&privacy_page);
    dialog.set_content_height(-1);
    dialog.add(&super::attachments::preferences_page(&dialog, ui, backend));

    if let Some(port_row) = port_row.as_ref() {
        let target_url_row = url_row.clone();
        port_row.connect_text_notify(move |row| {
            if let Ok(port) = managed_port_from_row(row)
                && let Ok(base_url) = managed_ollama_base_url(port)
            {
                target_url_row.set_text(&base_url);
            }
        });
    }

    if let Some(gpu_switch) = managed_gpu_switch {
        let target_dialog = dialog.clone();
        let target_ui = Rc::clone(ui);
        let target_backend = Rc::clone(backend);
        gpu_switch.connect_active_notify(move |switch| {
            if provider_change_is_blocked(&target_ui, &target_backend) {
                switch.set_active(managed_gpu_enabled(&target_backend));
                return;
            }

            match save_managed_gpu_acceleration(&target_backend, switch.is_active()) {
                Ok(changed) => {
                    target_ui
                        .toast_overlay
                        .add_toast(adw::Toast::new(&gettext("Managed hardware setting saved")));
                    if changed {
                        refresh_models(&target_ui, &target_backend);
                    }
                }
                Err(message) => {
                    target_dialog.add_toast(adw::Toast::new(&message));
                    switch.set_active(managed_gpu_enabled(&target_backend));
                }
            }
        });
    }

    let target_ui = Rc::clone(ui);
    let target_backend = Rc::clone(backend);
    let target_parent = parent.clone();
    let target_name_row = name_row.clone();
    let target_url_row = url_row.clone();
    let target_port_row = port_row.clone();
    let target_privacy_page = privacy_page.clone();
    let target_sharing_group = Rc::clone(&sharing_group);
    let target_dialog = dialog.downgrade();
    let target_provider_page = provider_page.downgrade();
    let expected_provider_id = provider.as_ref().map(|provider| provider.id.clone());
    save_button.connect_clicked(move |_| {
        let (Some(dialog), Some(provider_page)) =
            (target_dialog.upgrade(), target_provider_page.upgrade())
        else {
            return;
        };
        if provider_change_is_blocked(&target_ui, &target_backend) {
            return;
        }
        if certificate
            .as_ref()
            .is_some_and(|certificate| certificate.is_loading())
        {
            return;
        }

        let Some(current) = active_provider(&target_backend) else {
            target_ui.toast_overlay.add_toast(adw::Toast::new(&gettext(
                "Create or connect an instance first",
            )));
            return;
        };
        if expected_provider_id.as_deref() != Some(current.id.as_str()) {
            target_ui.toast_overlay.add_toast(adw::Toast::new(&gettext(
                "The active provider changed. Reopen Preferences to edit it.",
            )));
            return;
        }
        let base_url = if current.is_managed {
            let Some(port_row) = target_port_row.as_ref() else {
                target_ui
                    .toast_overlay
                    .add_toast(adw::Toast::new(&gettext("Managed port is unavailable")));
                return;
            };
            match managed_port_from_row(port_row).and_then(managed_ollama_base_url) {
                Ok(base_url) => base_url,
                Err(error) => {
                    show_error(&target_parent, &gettext("Managed port is invalid"), &error);
                    return;
                }
            }
        } else {
            target_url_row.text().to_string()
        };
        let update = ProviderUpdate {
            id: current.id.clone(),
            name: target_name_row.text().to_string(),
            ca_certificate: certificate
                .as_ref()
                .and_then(|certificate| certificate.certificate_for(&base_url)),
            base_url,
            is_default: true,
        };
        let candidate = match update.apply_to(&current) {
            Ok(provider) => provider,
            Err(error) => {
                show_error(&dialog, &gettext("Provider could not be saved"), &error);
                return;
            }
        };
        let verify_certificate = candidate.ca_certificate.is_some()
            && (candidate.ca_certificate != current.ca_certificate
                || candidate.base_url != current.base_url);
        let target_ui = target_ui.clone();
        let target_backend = target_backend.clone();
        let target_url_row = target_url_row.clone();
        let target_port_row = target_port_row.clone();
        let target_privacy_page = target_privacy_page.clone();
        let target_sharing_group = target_sharing_group.clone();
        provider_page.set_sensitive(false);
        gtk::glib::spawn_future_local(async move {
            if verify_certificate {
                let Some(result) =
                    provider_connection::verify(&dialog, &target_backend, candidate.clone(), false)
                        .await
                else {
                    return;
                };
                if let Err(error) =
                    result.and_then(|()| target_backend.network_policy.check(&candidate))
                {
                    provider_page.set_sensitive(true);
                    show_error(&dialog, &gettext("Ollama could not be connected"), &error);
                    return;
                }
            }
            provider_page.set_sensitive(true);
            if provider_change_is_blocked(&target_ui, &target_backend) {
                return;
            }
            if active_provider(&target_backend).as_ref() != Some(&current) {
                dialog.add_toast(adw::Toast::new(&gettext(
                    "The active provider changed. Reopen Preferences to edit it.",
                )));
                return;
            }
            match target_backend
                .repository
                .update_if_current(&current, update)
            {
                Ok(provider) => {
                    *target_backend.provider.borrow_mut() = Some(provider.clone());
                    target_url_row.set_text(&provider.base_url);
                    if let Some(port_row) = target_port_row.as_ref()
                        && let Ok(port) = managed_ollama_port_from_base_url(&provider.base_url)
                    {
                        port_row.set_text(&port.to_string());
                    }
                    update_provider_summary(&target_ui, &provider);
                    if let Some(group) = target_sharing_group.borrow_mut().take() {
                        target_privacy_page.remove(&group);
                    }
                    match super::privacy::sharing_group(&target_ui, &target_backend) {
                        Ok(group) => {
                            target_privacy_page.add(&group);
                            *target_sharing_group.borrow_mut() = Some(group);
                        }
                        Err(error) => show_error(
                            &dialog,
                            &gettext("Sharing permissions could not be loaded"),
                            &error,
                        ),
                    }
                    refresh_models(&target_ui, &target_backend);
                    target_ui
                        .toast_overlay
                        .add_toast(adw::Toast::new(&gettext("Provider saved")));
                }
                Err(error) => show_error(&dialog, &gettext("Provider could not be saved"), &error),
            }
        });
    });

    let target_ui = Rc::clone(ui);
    let target_backend = Rc::clone(backend);
    let target_dialog = dialog.clone();
    add_button.connect_clicked(move |_| {
        if provider_change_is_blocked(&target_ui, &target_backend) {
            return;
        }
        target_dialog.close();
        super::show_connect_external_dialog(&target_ui, &target_backend);
    });

    let target_ui = Rc::clone(ui);
    let target_backend = Rc::clone(backend);
    let target_dialog = dialog.clone();
    delete_button.connect_clicked(move |_| {
        if let Some(provider) = active_provider(&target_backend) {
            target_dialog.close();
            super::provider_controls::confirm_provider_delete(
                &target_ui,
                &target_backend,
                &provider.id,
            );
        }
    });

    dialog
}

fn managed_port_from_row(row: &adw::EntryRow) -> crate::error::Result<u16> {
    let port = row
        .text()
        .trim()
        .parse::<u16>()
        .map_err(|_| crate::error::MooseError::ManagedOllamaInvalidPort(0))?;
    validate_managed_ollama_port(port)
}
