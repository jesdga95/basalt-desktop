use crate::state::{Page, State};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ServerTab {
    #[default]
    Overview,
    Requests,
    Hardware,
    Versions,
    Config,
    Log,
    Catalog,
    Installed,
    Downloads,
    Storage,
    Connections,
    Api,
    Diagnostics,
    About,
}

impl ServerTab {
    pub fn for_page(page: Page) -> &'static [Self] {
        use ServerTab::*;
        match page {
            Page::Engine => &[Overview, Requests, Hardware, Versions, Config, Log],
            Page::Models => &[Catalog, Installed, Downloads, Storage],
            Page::Settings => &[Connections, Api, Diagnostics, About],
            _ => &[],
        }
    }
    pub fn title(self) -> &'static str {
        use ServerTab::*;
        match self {
            Overview => "Overview",
            Requests => "Requests",
            Hardware => "Hardware",
            Versions => "Versions",
            Config => "Config",
            Log => "Log",
            Catalog => "Catalog",
            Installed => "Installed",
            Downloads => "Downloads",
            Storage => "Storage",
            Connections => "Connections",
            Api => "API access",
            Diagnostics => "Diagnostics",
            About => "About",
        }
    }
    pub fn page(self) -> Page {
        use ServerTab::*;
        match self {
            Catalog | Installed | Downloads | Storage => Page::Models,
            Connections | Api | Diagnostics | About => Page::Settings,
            _ => Page::Engine,
        }
    }
}
impl State {
    pub fn tab(&self) -> ServerTab {
        if self.server_tab.page() == self.page {
            self.server_tab
        } else {
            ServerTab::for_page(self.page).first().copied().unwrap_or_default()
        }
    }
    pub fn open_tab(&mut self, tab: ServerTab) {
        if self.page != tab.page() {
            self.go(tab.page())
        }
        if self.tab() == tab {
            return;
        }
        if self.tab() == ServerTab::Api {
            self.reset_share_view();
            if tab == ServerTab::Connections {
                self.refresh_share();
            }
        }
        let was_storage = self.tab() == ServerTab::Storage;
        self.server_tab = tab;
        if tab == ServerTab::Storage {
            self.stop_plans();
        } else if was_storage {
            self.plan_models();
        }
        self.cache.remove("field-menu");
        match tab {
            ServerTab::Config => self.refresh_config_tab(),
            ServerTab::Storage => {
                self.refresh_settings_storage();
                self.fetch("/m/v1/settings");
                self.inventory()
            }
            ServerTab::Api if self.sharing().is_null() => self.refresh_share(),
            ServerTab::Diagnostics => self.refresh_diagnostics(),
            ServerTab::Hardware => self.refresh_settings_storage(),
            _ => {}
        }
    }
    /// Read again what the Diagnostics tab reports.
    pub(crate) fn refresh_diagnostics(&mut self) {
        self.fetch("/m/v1/hello");
        self.fetch("/a/v1/hello");
        self.fetch("/m/v1/machine");
        self.refresh_settings_storage();
        self.inventory();
        self.refresh_doctor();
    }
    pub fn shows_config(&self) -> bool {
        self.tab() == ServerTab::Config
    }
    pub fn config_dialog_open(&self) -> bool {
        matches!(self.modal.as_deref(), Some("config" | "config-review"))
    }
    pub fn shows_storage(&self) -> bool {
        matches!(
            self.tab(),
            ServerTab::Config
                | ServerTab::Storage
                | ServerTab::Hardware
                | ServerTab::Connections
                | ServerTab::Diagnostics
        )
    }
    pub fn shows_number(&self, key: &str) -> bool {
        self.tab()
            == match key {
                "settings-port" => ServerTab::Api,
                "settings-keep" => ServerTab::Versions,
                _ => ServerTab::Config,
            }
    }
}
