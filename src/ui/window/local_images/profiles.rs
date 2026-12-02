use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use gtk::glib;

use crate::{
    i18n::{gettext, gettext_f, ngettext_f},
    local_images::{Engine, ImageProfile, Model, Operation, Options, recipe_for},
    storage::ImageRequest,
};

use super::{Backend, image_page, navigation_row};

#[derive(Clone, Copy)]
enum DeviceStatus {
    Checking,
    GpuAvailable,
    NoGpu,
    Unverified,
}

pub(super) struct Controls {
    pub profile: adw::ComboRow,
    pub settings: adw::ActionRow,
    width: adw::SpinRow,
    height: adw::SpinRow,
    steps: adw::SpinRow,
    guidance: adw::SpinRow,
    seed: adw::SpinRow,
    custom_steps: adw::ExpanderRow,
    fixed_steps: adw::ActionRow,
    fixed_step_count: Cell<Option<u32>>,
    custom_guidance: adw::ExpanderRow,
    fixed_seed: adw::ExpanderRow,
    cpu: adw::SwitchRow,
    device_status: Cell<Option<DeviceStatus>>,
    device_probe: RefCell<Option<(Engine, Operation)>>,
    profiles: RefCell<Vec<ImageProfile>>,
    current_model: RefCell<Option<String>>,
    saved_model: RefCell<Option<String>>,
    updating: Cell<bool>,
}

impl Controls {
    pub(super) fn new(
        navigation: &adw::NavigationView,
        previous: Option<&ImageRequest>,
    ) -> Rc<Self> {
        let options = previous
            .map(|request| request.options.clone())
            .unwrap_or_default();
        let profile = adw::ComboRow::builder()
            .title(gettext("Profile"))
            .use_markup(false)
            .visible(false)
            .build();
        let settings = navigation_row(
            &gettext("Image Settings"),
            Some("preferences-system-symbolic"),
        );
        let (page, _, content) = image_page(&gettext("Image Settings"));

        let dimensions = adw::PreferencesGroup::builder()
            .title(gettext("Image Size"))
            .build();
        let width = spin(
            &gettext("Width"),
            256.0,
            2048.0,
            64.0,
            f64::from(options.width),
        );
        let height = spin(
            &gettext("Height"),
            256.0,
            2048.0,
            64.0,
            f64::from(options.height),
        );
        for row in [&width, &height] {
            row.set_subtitle(&gettext("Pixels"));
            dimensions.add(row);
        }
        content.add(&dimensions);

        let sampling = adw::PreferencesGroup::builder()
            .title(gettext("Sampling"))
            .build();
        let steps = spin(
            &gettext("Steps"),
            1.0,
            100.0,
            1.0,
            f64::from(options.steps.unwrap_or(20)),
        );
        let custom_steps = custom_setting(
            &gettext("Custom Steps"),
            &gettext("Use the engine’s default when turned off"),
            &steps,
            options.steps.is_some(),
        );
        let fixed_steps = adw::ActionRow::builder()
            .title(gettext("Steps"))
            .visible(false)
            .build();
        sampling.add(&fixed_steps);
        let guidance = spin(
            &gettext("Guidance"),
            0.0,
            30.0,
            0.5,
            options.guidance.map(f64::from).unwrap_or(7.0),
        );
        guidance.set_digits(1);
        let custom_guidance = custom_setting(
            &gettext("Custom Guidance"),
            &gettext("Control how closely the result follows the prompt"),
            &guidance,
            options.guidance.is_some(),
        );
        let seed = spin(
            &gettext("Seed"),
            0.0,
            f64::from(u32::MAX),
            1.0,
            f64::from(options.seed.unwrap_or(0)),
        );
        let fixed_seed = custom_setting(
            &gettext("Fixed Seed"),
            &gettext("Use the same starting noise for repeatable results"),
            &seed,
            options.seed.is_some(),
        );
        for row in [&custom_steps, &custom_guidance, &fixed_seed] {
            sampling.add(row);
        }
        content.add(&sampling);

        let device = adw::PreferencesGroup::builder()
            .title(gettext("Processing"))
            .build();
        let cpu = adw::SwitchRow::builder()
            .title(gettext("Use CPU"))
            .subtitle(gettext("Use when the graphics card cannot load the model"))
            .active(options.cpu)
            .build();
        device.add(&cpu);
        content.add(&device);

        let controls = Rc::new(Self {
            profile,
            settings,
            width,
            height,
            steps,
            guidance,
            seed,
            custom_steps,
            fixed_steps,
            fixed_step_count: Cell::new(None),
            custom_guidance,
            fixed_seed,
            cpu,
            device_status: Cell::new(None),
            device_probe: RefCell::new(None),
            profiles: RefCell::new(Vec::new()),
            current_model: RefCell::new(None),
            saved_model: RefCell::new(previous.map(|request| request.model_id.clone())),
            updating: Cell::new(false),
        });

        let navigation = navigation.downgrade();
        let open_settings = move || {
            if let Some(navigation) = navigation.upgrade() {
                navigation.push(&page);
            }
        };
        let open_custom = open_settings.clone();
        controls
            .settings
            .connect_activated(move |_| open_settings());
        let weak = Rc::downgrade(&controls);
        controls.profile.connect_selected_notify(move |row| {
            let Some(controls) = weak.upgrade().filter(|controls| !controls.updating.get()) else {
                return;
            };
            let index = row.selected() as usize;
            let selected = controls.profiles.borrow().get(index).cloned();
            if let Some(profile) = selected {
                controls.updating.set(true);
                controls.apply_profile(&profile.options);
                controls.updating.set(false);
                controls.sync_profile();
            } else if index == controls.profiles.borrow().len() {
                open_custom();
            }
        });
        let sync = {
            let controls = Rc::downgrade(&controls);
            move || {
                if let Some(controls) = controls.upgrade() {
                    controls.sync_profile();
                }
            }
        };
        for row in [
            &controls.width,
            &controls.height,
            &controls.steps,
            &controls.guidance,
        ] {
            let sync = sync.clone();
            row.connect_value_notify(move |_| sync());
        }
        for row in [&controls.custom_steps, &controls.custom_guidance] {
            let sync = sync.clone();
            row.connect_enable_expansion_notify(move |_| sync());
        }
        let weak = Rc::downgrade(&controls);
        controls.cpu.connect_active_notify(move |_| {
            if let Some(controls) = weak.upgrade() {
                controls.sync_summary(&controls.options());
            }
        });
        controls.sync_profile();
        controls
    }

    pub(super) fn check_processing(self: &Rc<Self>, backend: &Backend, engine: Option<Engine>) {
        let mut probe = self.device_probe.borrow_mut();
        if probe.as_ref().map(|(engine, _)| engine) == engine.as_ref() {
            return;
        }
        if let Some((_, operation)) = probe.take() {
            operation.cancel();
        }
        self.device_status
            .set(engine.as_ref().map(|_| DeviceStatus::Checking));
        self.sync_summary(&self.options());
        let Some(engine) = engine else { return };
        let operation = Operation::default();
        *probe = Some((engine.clone(), operation.clone()));

        let cache = backend.paths.cache_dir().join("image-work");
        let work = operation.clone();
        let task = backend
            .runtime
            .spawn_blocking(move || engine.gpu_available(&cache, &work));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let status = match task.await {
                Ok(Ok(Some(true))) => DeviceStatus::GpuAvailable,
                Ok(Ok(Some(false))) => DeviceStatus::NoGpu,
                _ => DeviceStatus::Unverified,
            };
            if let Some(controls) = weak.upgrade().filter(|_| !operation.is_cancelled()) {
                controls.device_status.set(Some(status));
                controls.sync_summary(&controls.options());
            }
        });
    }

    pub(super) fn set_model(&self, model: Option<&Model>) {
        let Some(model) = model else {
            self.profile.set_visible(false);
            return;
        };
        if self.current_model.borrow().as_deref() == Some(model.id.as_str()) {
            self.profile.set_visible(!self.profiles.borrow().is_empty());
            return;
        }
        *self.current_model.borrow_mut() = Some(model.id.clone());
        let restore = self.saved_model.borrow_mut().take().as_deref() == Some(model.id.as_str());
        let recipe = recipe_for(model);
        let fixed_steps = recipe
            .and_then(|recipe| recipe.sampling)
            .and_then(|sampling| sampling.sigmas)
            .map(|schedule| schedule.steps);
        let profiles = recipe.map(|recipe| recipe.profiles()).unwrap_or_default();
        let mut names = profiles
            .iter()
            .map(|profile| gettext(profile.name))
            .collect::<Vec<_>>();
        names.push(gettext("Custom"));
        let names = names.iter().map(String::as_str).collect::<Vec<_>>();

        self.updating.set(true);
        self.fixed_step_count.set(fixed_steps);
        self.custom_steps.set_visible(fixed_steps.is_none());
        self.fixed_steps.set_visible(fixed_steps.is_some());
        if let Some(steps) = fixed_steps {
            self.fixed_steps.set_subtitle(&gettext_f(
                "{steps} steps required by this model",
                &[("steps", &steps.to_string())],
            ));
        }
        if !restore {
            let defaults = profiles
                .first()
                .map(|profile| profile.options.clone())
                .unwrap_or_default();
            self.apply_profile(&defaults);
        }
        self.profile.set_visible(!profiles.is_empty());
        *self.profiles.borrow_mut() = profiles;
        self.profile.set_model(Some(&gtk::StringList::new(&names)));
        self.updating.set(false);
        self.sync_profile();
    }

    pub(super) fn options(&self) -> Options {
        Options {
            width: self.width.value() as u32,
            height: self.height.value() as u32,
            steps: self.fixed_step_count.get().or_else(|| {
                self.custom_steps
                    .enables_expansion()
                    .then(|| self.steps.value() as u32)
            }),
            guidance: self
                .custom_guidance
                .enables_expansion()
                .then(|| self.guidance.value() as f32),
            seed: self
                .fixed_seed
                .enables_expansion()
                .then(|| self.seed.value() as u32),
            cpu: self.cpu.is_active(),
        }
    }

    fn apply_profile(&self, options: &Options) {
        self.width.set_value(f64::from(options.width));
        self.height.set_value(f64::from(options.height));
        self.steps.set_value(f64::from(options.steps.unwrap_or(20)));
        self.guidance
            .set_value(options.guidance.map(f64::from).unwrap_or(7.0));
        self.custom_steps
            .set_enable_expansion(options.steps.is_some());
        self.custom_guidance
            .set_enable_expansion(options.guidance.is_some());
    }

    fn sync_profile(&self) {
        if self.updating.get() {
            return;
        }
        let options = self.options();
        self.sync_summary(&options);
        let index = {
            let profiles = self.profiles.borrow();
            if profiles.is_empty() {
                return;
            }
            profiles
                .iter()
                .position(|profile| profile.matches(&options))
                .unwrap_or(profiles.len())
        };
        self.updating.set(true);
        self.profile.set_selected(index as u32);
        self.updating.set(false);
    }

    fn sync_summary(&self, options: &Options) {
        let size = format!("{} × {} px", options.width, options.height);
        let mut summary = if let Some(steps) = options.steps {
            ngettext_f(
                "{size} · {steps} step",
                "{size} · {steps} steps",
                steps,
                &[("size", &size), ("steps", &steps.to_string())],
            )
        } else {
            size
        };
        if let Some(status) = self.device_status.get() {
            let device = if options.cpu {
                gettext("CPU selected")
            } else {
                match status {
                    DeviceStatus::Checking => gettext("Checking GPU…"),
                    DeviceStatus::GpuAvailable => gettext("GPU available"),
                    DeviceStatus::NoGpu => gettext("No GPU detected"),
                    DeviceStatus::Unverified => gettext("Device unverified"),
                }
            };
            summary = gettext_f(
                "{summary} · {device}",
                &[("summary", &summary), ("device", &device)],
            );
        }
        self.settings.set_subtitle(&summary);
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        if let Some((_, probe)) = self.device_probe.get_mut().take() {
            probe.cancel();
        }
    }
}

fn spin(title: &str, min: f64, max: f64, step: f64, value: f64) -> adw::SpinRow {
    let spin = adw::SpinRow::with_range(min, max, step);
    spin.set_title(title);
    spin.set_snap_to_ticks(true);
    spin.set_value(value);
    spin
}

fn custom_setting(
    title: &str,
    subtitle: &str,
    value: &adw::SpinRow,
    enabled: bool,
) -> adw::ExpanderRow {
    let setting = adw::ExpanderRow::builder()
        .title(title)
        .subtitle(subtitle)
        .show_enable_switch(true)
        .enable_expansion(enabled)
        .build();
    setting.add_row(value);
    setting
}
