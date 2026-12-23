use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use adw::prelude::*;
use gtk::{gio, glib};

use crate::{
    error::{MooseError, Result},
    i18n::{gettext, gettext_noop},
    providers::{Provider, ProviderCaCertificate, ProviderKind, client::ProviderClient},
};

use super::{Backend, show_error};

type CertificateSelection = Rc<RefCell<Option<(String, ProviderCaCertificate)>>>;

pub(super) struct CertificateControls {
    pub(super) row: adw::ExpanderRow,
    kind: ProviderKind,
    selection: CertificateSelection,
    loading: Rc<Cell<bool>>,
}

impl CertificateControls {
    pub(super) fn new(
        url: &adw::EntryRow,
        kind: ProviderKind,
        certificate: Option<ProviderCaCertificate>,
        on_change: impl Fn() + 'static,
    ) -> Self {
        let selection = Rc::new(RefCell::new(https_url(kind, &url.text()).zip(certificate)));
        let loading = Rc::new(Cell::new(false));
        let row = adw::ExpanderRow::builder()
            .title(gettext("Certificate Authority"))
            .build();
        let import = adw::ActionRow::builder()
            .title(gettext("Import CA Certificate…"))
            .subtitle(gettext("Use a public CA certificate from a source you trust. It applies only to this connection."))
            .activatable(true)
            .build();
        let remove = adw::ActionRow::builder()
            .title(gettext("Remove CA Certificate"))
            .activatable(true)
            .build();
        row.add_row(&import);
        row.add_row(&remove);
        let refresh = {
            let row = row.downgrade();
            let remove = remove.downgrade();
            let selection = selection.clone();
            move |url: &adw::EntryRow| {
                let (Some(row), Some(remove)) = (row.upgrade(), remove.upgrade()) else {
                    return;
                };
                let https = https_url(kind, &url.text());
                let selection = selection.borrow();
                let certificate = selection
                    .as_ref()
                    .filter(|(bound_url, _)| https.as_ref() == Some(bound_url))
                    .map(|(_, certificate)| certificate);
                row.set_visible(url.get_visible() && https.is_some());
                row.set_subtitle(&gettext(if certificate.is_some() {
                    gettext_noop("Custom CA certificate")
                } else {
                    gettext_noop("Default certificate authorities")
                }));
                let fingerprint = certificate.map(ProviderCaCertificate::fingerprint);
                row.set_tooltip_text(fingerprint.as_deref());
                remove.set_visible(certificate.is_some());
            }
        };
        refresh(url);
        let refresh_on_url = refresh.clone();
        url.connect_text_notify(move |url| refresh_on_url(url));
        let refresh_on_visibility = refresh.clone();
        url.connect_visible_notify(move |url| refresh_on_visibility(url));

        let on_change = Rc::new(on_change);
        let target_url = url.downgrade();
        let target_selection = selection.clone();
        let target_refresh = refresh.clone();
        let target_on_change = on_change.clone();
        let target_loading = loading.clone();
        let target_row = row.downgrade();
        import.connect_activated(move |import| {
            let Some(url) = target_url.upgrade() else {
                return;
            };
            let Some(bound_url) = https_url(kind, &url.text()) else {
                return;
            };
            let Some(window) = import.root().and_downcast::<gtk::Window>() else {
                return;
            };
            let Some(row) = target_row.upgrade() else {
                return;
            };
            if target_loading.replace(true) {
                return;
            }
            row.set_sensitive(false);
            let picker = gtk::FileDialog::builder()
                .title(gettext("Import CA Certificate"))
                .accept_label(gettext("Import"))
                .build();
            let selection = target_selection.clone();
            let refresh = target_refresh.clone();
            let on_change = target_on_change.clone();
            let loading = target_loading.clone();
            let import = import.clone();
            glib::spawn_future_local(async move {
                let result = match picker.open_future(Some(&window)).await {
                    Ok(file) => read_certificate(&file).await.map(Some),
                    Err(error)
                        if error.matches(gtk::DialogError::Dismissed)
                            || error.matches(gtk::DialogError::Cancelled) =>
                    {
                        Ok(None)
                    }
                    Err(_) => Err(MooseError::ProviderRequest(gettext(
                        "The CA certificate file could not be opened.",
                    ))),
                };
                loading.set(false);
                row.set_sensitive(true);
                if import.root().is_none()
                    || !url.get_visible()
                    || https_url(kind, &url.text()).as_ref() != Some(&bound_url)
                {
                    return;
                }
                match result {
                    Ok(Some(certificate)) => {
                        selection.replace(Some((bound_url, certificate)));
                        refresh(&url);
                        on_change();
                    }
                    Err(error) => {
                        show_error(
                            &import,
                            &gettext("CA certificate could not be imported"),
                            &error,
                        );
                    }
                    Ok(None) => {}
                }
            });
        });

        let target_url = url.downgrade();
        let target_selection = selection.clone();
        remove.connect_activated(move |_| {
            if let Some(url) = target_url.upgrade() {
                target_selection.replace(None);
                refresh(&url);
                on_change();
            }
        });
        Self {
            row,
            kind,
            selection,
            loading,
        }
    }

    pub(super) fn is_loading(&self) -> bool {
        self.loading.get()
    }

    pub(super) fn certificate_for(&self, url: &str) -> Option<ProviderCaCertificate> {
        let url = https_url(self.kind, url)?;
        self.selection
            .borrow()
            .as_ref()
            .filter(|(bound_url, _)| *bound_url == url)
            .map(|(_, certificate)| certificate.clone())
    }
}

fn https_url(kind: ProviderKind, value: &str) -> Option<String> {
    let url = kind.validate_url(value).ok()?;
    (reqwest::Url::parse(&url).ok()?.scheme() == "https").then_some(url)
}

async fn read_certificate(file: &gio::File) -> Result<ProviderCaCertificate> {
    let read_error =
        |_| MooseError::ProviderRequest(gettext("The CA certificate file could not be read."));
    let stream = file
        .read_future(glib::Priority::DEFAULT)
        .await
        .map_err(read_error)?;
    let limit = ProviderCaCertificate::MAX_BYTES + 1;
    let mut bytes = Vec::new();
    while bytes.len() < limit {
        let chunk = stream
            .read_bytes_future(limit - bytes.len(), glib::Priority::DEFAULT)
            .await
            .map_err(read_error)?;
        if chunk.is_empty() {
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    ProviderCaCertificate::from_file(&bytes)
}

pub(super) async fn verify(
    dialog: &impl IsA<adw::Dialog>,
    backend: &Backend,
    provider: Provider,
    allow_enabling_external_connections: bool,
) -> Option<Result<()>> {
    if allow_enabling_external_connections && backend.network_policy.local_only() {
        let prompt = adw::AlertDialog::builder()
            .heading(gettext("Turn Off Local Only?"))
            .body(gettext("Moose needs to enable external connections to check this server. You can turn Local Only back on in Privacy settings."))
            .build();
        prompt.add_response("cancel", &gettext("Cancel"));
        prompt.add_response("enable", &gettext("Turn Off Local Only"));
        prompt.set_default_response(Some("cancel"));
        prompt.set_close_response("cancel");
        if prompt.choose_future(Some(dialog.as_ref())).await != "enable" {
            return None;
        }
        if let Err(error) = backend.repository.set_local_only(false) {
            return Some(Err(error));
        }
        backend.network_policy.set_local_only(false);
    }
    let policy = backend.network_policy.clone();
    let request = backend.runtime.spawn(async move {
        tokio::time::timeout(
            Duration::from_secs(12),
            ProviderClient::verify_connection(provider, policy),
        )
        .await
        .unwrap_or_else(|_| {
            Err(MooseError::ProviderRequest(gettext(
                "The server did not respond in time. Check the address and try again.",
            )))
        })
    });
    let abort = request.abort_handle();
    let closed = Rc::new(Cell::new(false));
    let target_closed = closed.clone();
    let handler = dialog.connect_closed(move |_| {
        target_closed.set(true);
        abort.abort();
    });
    let result = request.await;
    dialog.disconnect(handler);
    if closed.get() {
        return None;
    }
    Some(result.unwrap_or_else(|_| {
        Err(MooseError::ProviderRequest(gettext(
            "The connection check stopped. Try again.",
        )))
    }))
}
