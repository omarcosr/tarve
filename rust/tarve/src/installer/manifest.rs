//! What `tarve package --format setup` bakes into the app (packages/core/setup/manifest.ts, the
//! JSON setup-build.ts writes) and the wizard's own texts (setup/strings.ts).
use crate::FileTypeAssociation;
use crate::api::json_text::Json;

/// A wizard text in one language, or per language.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Localized {
    Text(String),
    ByLanguage(Vec<(String, String)>),
}

/// A built-in choice of the wizard: shown or not, and its default.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Toggle {
    pub enabled: bool,
    pub default: bool,
    pub label: Option<Localized>,
    pub description: Option<Localized>,
    /// Startup: the Run entry's arguments; launch: the app's arguments.
    pub args: Vec<String>,
    /// Startup: the installed app run with these arguments instead of a Run entry, and on uninstall `undo`.
    pub command: Option<Vec<String>>,
    pub undo: Option<Vec<String>>,
}

/// An app-defined checkbox whose `command` runs the installed app when it is checked.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CustomOption {
    pub id: String,
    pub label: Localized,
    pub description: Option<Localized>,
    pub default: bool,
    pub command: Option<Vec<String>>,
    pub undo: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Options {
    pub directory: bool,
    pub language: bool,
    pub desktop_shortcut: Toggle,
    pub startup: Toggle,
    pub launch: Toggle,
    pub custom: Vec<CustomOption>,
}

/// Argument lists the app's own executable runs at fixed points.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Hooks {
    pub before_install: Vec<Vec<String>>,
    pub after_install: Vec<Vec<String>>,
    pub before_uninstall: Vec<Vec<String>>,
}

/// Traces of an earlier installer of the same app the setup removes.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Previous {
    pub uninstall_keys: Vec<String>,
    pub files: Vec<String>,
    pub shortcuts: Vec<String>,
}

/// Everything the installer knows about the app it installs.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Manifest {
    pub name: String,
    pub version: String,
    pub app_id: String,
    pub publisher: Option<String>,
    pub description: Option<String>,
    pub homepage: Option<String>,
    /// File name of the executable in the install folder.
    pub executable: String,
    /// Folder name under %LOCALAPPDATA%\Programs.
    pub directory: String,
    pub shortcut_name: String,
    pub languages: Vec<String>,
    pub options: Options,
    pub hooks: Hooks,
    pub previous: Previous,
    pub protocols: Vec<String>,
    pub file_types: Vec<FileTypeAssociation>,
    /// Texts the app overrides or adds, per language then key.
    pub strings: Vec<(String, Vec<(String, String)>)>,
    pub accent: Option<String>,
    /// Whether the app has an icon the wizard shows.
    pub icon: bool,
}

fn text(value: &Json, key: &str) -> Option<String> {
    value.get(key).and_then(Json::as_str).map(str::to_string)
}

fn strings(value: Option<&Json>) -> Vec<String> {
    value
        .and_then(Json::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Json::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn optional_strings(value: Option<&Json>) -> Option<Vec<String>> {
    value
        .filter(|value| matches!(value, Json::Array(_)))
        .map(|value| strings(Some(value)))
}

fn localized(value: Option<&Json>) -> Option<Localized> {
    match value? {
        Json::String(text) => Some(Localized::Text(text.clone())),
        Json::Object(map) => Some(Localized::ByLanguage(
            map.iter()
                .filter_map(|(language, text)| Some((language.clone(), text.as_str()?.to_string())))
                .collect(),
        )),
        _ => None,
    }
}

fn toggle(value: Option<&Json>) -> Toggle {
    let Some(value) = value else {
        return Toggle::default();
    };
    let flag = |key: &str| value.get(key).and_then(Json::as_bool).unwrap_or(false);
    Toggle {
        enabled: flag("enabled"),
        default: flag("default"),
        label: localized(value.get("label")),
        description: localized(value.get("description")),
        args: strings(value.get("args")),
        command: optional_strings(value.get("command")),
        undo: optional_strings(value.get("undo")),
    }
}

fn hooks(value: Option<&Json>) -> Vec<Vec<String>> {
    value
        .and_then(Json::as_array)
        .map(|lists| lists.iter().map(|list| strings(Some(list))).collect())
        .unwrap_or_default()
}

impl Manifest {
    /// The manifest setup-build.ts wrote (`parseSetupManifest`: the keys it cannot do without).
    pub(crate) fn parse(json: &str) -> Result<Self, String> {
        let value = Json::read(json).ok_or("setup manifest: not JSON")?;
        let required = |key: &str| {
            text(&value, key)
                .filter(|text| !text.is_empty())
                .ok_or_else(|| format!("setup manifest: {key} is missing"))
        };
        let languages = strings(value.get("languages"));
        if languages.is_empty() {
            return Err("setup manifest: languages are missing".into());
        }
        let options = value.get("options").cloned().unwrap_or(Json::Null);
        let custom = options
            .get("custom")
            .and_then(Json::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|item| CustomOption {
                        id: text(item, "id").unwrap_or_default(),
                        label: localized(item.get("label"))
                            .unwrap_or(Localized::Text(String::new())),
                        description: localized(item.get("description")),
                        default: item.get("default").and_then(Json::as_bool).unwrap_or(false),
                        command: optional_strings(item.get("command")),
                        undo: optional_strings(item.get("undo")),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let hooks_value = value.get("hooks");
        let previous = value.get("previous");
        let file_types = value
            .get("fileTypes")
            .and_then(Json::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|item| FileTypeAssociation {
                        ext: text(item, "ext").unwrap_or_default(),
                        name: text(item, "name").unwrap_or_default(),
                        icon: text(item, "icon"),
                        mime: text(item, "mime"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let overrides = value
            .get("strings")
            .and_then(Json::as_object)
            .map(|languages| {
                languages
                    .iter()
                    .map(|(language, texts)| {
                        let texts = texts
                            .as_object()
                            .map(|texts| {
                                texts
                                    .iter()
                                    .filter_map(|(key, text)| {
                                        Some((key.clone(), text.as_str()?.to_string()))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        (language.clone(), texts)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            name: required("name")?,
            version: required("version")?,
            app_id: required("appId")?,
            publisher: text(&value, "publisher"),
            description: text(&value, "description"),
            homepage: text(&value, "homepage"),
            executable: required("executable")?,
            directory: required("directory")?,
            shortcut_name: required("shortcutName")?,
            languages,
            options: Options {
                directory: options
                    .get("directory")
                    .and_then(Json::as_bool)
                    .unwrap_or(false),
                language: options
                    .get("language")
                    .and_then(Json::as_bool)
                    .unwrap_or(false),
                desktop_shortcut: toggle(options.get("desktopShortcut")),
                startup: toggle(options.get("startup")),
                launch: toggle(options.get("launch")),
                custom,
            },
            hooks: Hooks {
                before_install: hooks(hooks_value.and_then(|hooks| hooks.get("beforeInstall"))),
                after_install: hooks(hooks_value.and_then(|hooks| hooks.get("afterInstall"))),
                before_uninstall: hooks(hooks_value.and_then(|hooks| hooks.get("beforeUninstall"))),
            },
            previous: Previous {
                uninstall_keys: strings(
                    previous.and_then(|previous| previous.get("uninstallKeys")),
                ),
                files: strings(previous.and_then(|previous| previous.get("files"))),
                shortcuts: strings(previous.and_then(|previous| previous.get("shortcuts"))),
            },
            protocols: strings(value.get("protocols")),
            file_types,
            strings: overrides,
            accent: text(&value, "accent"),
            icon: value.get("icon").and_then(Json::as_bool).unwrap_or(false),
        })
    }

    fn override_text(&self, language: &str, key: &str) -> Option<&str> {
        let texts = &self.strings.iter().find(|(name, _)| name == language)?.1;
        texts
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, text)| text.as_str())
    }
}

/// The text of a `Localized` value in `language`, falling back to English, then to any language.
pub(crate) fn localized_text(value: Option<&Localized>, language: &str) -> Option<String> {
    match value? {
        Localized::Text(text) => Some(text.clone()),
        Localized::ByLanguage(texts) => {
            let base = language.split('-').next().unwrap_or(language);
            let get = |wanted: &str| {
                texts
                    .iter()
                    .find(|(name, _)| name == wanted)
                    .map(|(_, text)| text.clone())
            };
            get(language)
                .or_else(|| get(base))
                .or_else(|| get("en"))
                .or_else(|| texts.first().map(|(_, text)| text.clone()))
        }
    }
}

/// A folder (or shortcut) name: no characters Windows refuses, no trailing dots or spaces.
pub(crate) fn install_folder_name(name: &str) -> String {
    let mut folder = String::with_capacity(name.len());
    let mut space = false;
    for c in name.chars() {
        let refused =
            matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 0x20;
        if refused || c.is_whitespace() {
            space = true;
            continue;
        }
        if space && !folder.is_empty() {
            folder.push(' ');
        }
        space = false;
        folder.push(c);
    }
    let folder = folder.trim_end_matches(['.', ' ']);
    if folder.is_empty() {
        "App".into()
    } else {
        folder.to_string()
    }
}

macro_rules! keys {
    ($($key:ident $name:literal $en:literal $pt:literal;)*) => {
        /// A wizard text (setup/strings.ts `SetupStringKey`).
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Key {
            $($key,)*
        }

        impl Key {
            #[cfg(test)]
            pub(crate) const ALL: &[Self] = &[$(Self::$key,)*];

            /// Its name in `tarve.installer.strings`.
            pub(crate) fn name(self) -> &'static str {
                match self {
                    $(Self::$key => $name,)*
                }
            }

            fn english(self) -> &'static str {
                match self {
                    $(Self::$key => $en,)*
                }
            }

            fn portuguese(self) -> &'static str {
                match self {
                    $(Self::$key => $pt,)*
                }
            }
        }
    };
}

keys! {
    Title "title" "{name} Setup" "Instalação do {name}";
    WelcomeTitle "welcomeTitle" "Welcome to {name}" "Bem-vindo ao {name}";
    WelcomeText "welcomeText" "This wizard installs {name} {version} for your user account. No administrator rights are needed." "Este assistente instala o {name} {version} para a sua conta de usuário. Não precisa de permissão de administrador.";
    Language "language" "Language" "Idioma";
    Next "next" "Next" "Avançar";
    Back "back" "Back" "Voltar";
    Install "install" "Install" "Instalar";
    Finish "finish" "Finish" "Concluir";
    Cancel "cancel" "Cancel" "Cancelar";
    Browse "browse" "Browse…" "Procurar…";
    OptionsTitle "optionsTitle" "Options" "Opções";
    OptionsText "optionsText" "Choose what the setup does besides copying {name}." "Escolha o que a instalação faz além de copiar o {name}.";
    DirectoryTitle "directoryTitle" "Install folder" "Pasta de instalação";
    DirectoryText "directoryText" "{name} will be installed in this folder." "O {name} será instalado nesta pasta.";
    DirectoryInvalid "directoryInvalid" "Enter a full folder path on this computer (for example C:\\Users\\you\\Apps\\{name})." "Informe o caminho completo de uma pasta neste computador (por exemplo C:\\Users\\você\\Apps\\{name}).";
    DirectoryNotWritable "directoryNotWritable" "You cannot write to this folder without administrator rights. Choose a folder of your own, such as the default one." "Esta pasta exige permissão de administrador. Escolha uma pasta sua, como a sugerida.";
    DirectoryNotEmpty "directoryNotEmpty" "This folder holds other files; they stay untouched." "Esta pasta contém outros arquivos; eles não serão alterados.";
    DesktopShortcut "desktopShortcut" "Create a desktop shortcut" "Criar atalho na área de trabalho";
    Startup "startup" "Start {name} when you sign in to Windows" "Iniciar o {name} ao entrar no Windows";
    Launch "launch" "Open {name} when done" "Abrir o {name} ao concluir";
    InstallingTitle "installingTitle" "Installing {name}" "Instalando o {name}";
    InstallingText "installingText" "This takes a few seconds." "Isso leva alguns segundos.";
    StepPrepare "stepPrepare" "Preparing…" "Preparando…";
    StepStop "stepStop" "Closing {name}…" "Fechando o {name}…";
    StepCopy "stepCopy" "Copying {name}…" "Copiando o {name}…";
    StepShortcuts "stepShortcuts" "Creating shortcuts…" "Criando atalhos…";
    StepRegistry "stepRegistry" "Registering {name} with Windows…" "Registrando o {name} no Windows…";
    StepHooks "stepHooks" "Finishing…" "Finalizando…";
    StepCleanup "stepCleanup" "Removing files…" "Removendo arquivos…";
    DoneTitle "doneTitle" "{name} is installed" "{name} instalado";
    DoneText "doneText" "{name} {version} is ready in {folder}. Remove it any time from Windows Settings, Apps." "O {name} {version} está pronto em {folder}. Remova-o quando quiser em Configurações do Windows, Aplicativos.";
    FailedTitle "failedTitle" "Setup could not finish" "A instalação não foi concluída";
    FailedText "failedText" "{name} was not installed." "O {name} não foi instalado.";
    Retry "retry" "Try again" "Tentar de novo";
    UninstallTitle "uninstallTitle" "Remove {name}?" "Remover o {name}?";
    UninstallText "uninstallText" "This removes {name} and its shortcuts from your computer. Your settings and data stay." "Isto remove o {name} e seus atalhos do computador. Suas configurações e dados ficam.";
    Uninstall "uninstall" "Remove" "Remover";
    UninstallingTitle "uninstallingTitle" "Removing {name}" "Removendo o {name}";
    UninstalledTitle "uninstalledTitle" "{name} was removed" "{name} foi removido";
    UninstalledText "uninstalledText" "Thanks for using {name}." "Obrigado por usar o {name}.";
    UninstallFailedTitle "uninstallFailedTitle" "{name} could not be removed" "Não foi possível remover o {name}";
    StopFailed "stopFailed" "Close {name} and try again." "Feche o {name} e tente novamente.";
    HookFailed "hookFailed" "{name} reported a problem (exit code {code})." "O {name} relatou um problema (código {code}).";
    SpaceRequired "spaceRequired" "Space required: {size}" "Espaço necessário: {size}";
    Version "version" "Version {version}" "Versão {version}";
    Close "close" "Close" "Fechar";
    UpdateText "updateText" "{name} {installed} is already installed. This wizard updates it to version {version}; your settings and data stay." "O {name} {installed} já está instalado. Este assistente vai atualizá-lo para a versão {version}; suas configurações e dados são mantidos.";
    UpdateUnknownText "updateUnknownText" "{name} is already installed. This wizard updates it to version {version}; your settings and data stay." "O {name} já está instalado. Este assistente vai atualizá-lo para a versão {version}; suas configurações e dados são mantidos.";
    ReinstallText "reinstallText" "{name} {version} is already installed. This wizard installs it again; your settings and data stay." "O {name} {version} já está instalado. Este assistente vai instalá-lo de novo; suas configurações e dados são mantidos.";
    DowngradeText "downgradeText" "A newer version of {name} ({installed}) is installed. This wizard replaces it with version {version}; your settings and data stay." "Uma versão mais nova do {name} ({installed}) está instalada. Este assistente vai substituí-la pela versão {version}; suas configurações e dados são mantidos.";
    InstalledIn "installedIn" "Installed in" "Instalado em";
    Update "update" "Update" "Atualizar";
    Reinstall "reinstall" "Reinstall" "Reinstalar";
    UpdatingTitle "updatingTitle" "Updating {name}" "Atualizando o {name}";
    UpdatedTitle "updatedTitle" "{name} is updated" "{name} atualizado";
    UpdateFailedText "updateFailedText" "{name} was not updated." "O {name} não foi atualizado.";
}

/// The language names the picker shows.
pub(crate) fn language_name(code: &str) -> &str {
    match code {
        "en" => "English",
        "pt-BR" => "Português (Brasil)",
        other => other,
    }
}

/// The installer language for a system locale: the manifest's first language that matches
/// (`pt-BR`, then `pt`), else its first.
pub(crate) fn pick_language(languages: &[String], locale: Option<&str>) -> String {
    let wanted = locale
        .unwrap_or_default()
        .replacen('_', "-", 1)
        .to_lowercase();
    if !wanted.is_empty() {
        if let Some(exact) = languages
            .iter()
            .find(|language| language.to_lowercase() == wanted)
        {
            return exact.clone();
        }
        let base = wanted.split('-').next().unwrap_or_default();
        if let Some(family) = languages
            .iter()
            .find(|language| language.to_lowercase().split('-').next() == Some(base))
        {
            return family.clone();
        }
    }
    languages.first().cloned().unwrap_or_else(|| "en".into())
}

/// A size in binary units (`12.3 MB`), as JavaScript's `toFixed` rounds.
pub(crate) fn format_size(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    if bytes < 1024 * 1024 {
        return format!("{} KB", ((bytes as f64 / 1024.0).round() as u64).max(1));
    }
    let size = bytes as f64 / MB;
    if bytes < 10 * 1024 * 1024 {
        format!("{:.1} MB", (size * 10.0).round() / 10.0)
    } else {
        format!("{} MB", size.round())
    }
}

/// The text of `key` in `language`: the app's override, else the built-in one, else English, with
/// `{name}`, `{version}`, `{publisher}` and `params` filled in.
pub(crate) fn setup_text(
    manifest: &Manifest,
    language: &str,
    key: Key,
    params: &[(&str, String)],
) -> String {
    let base = language.split('-').next().unwrap_or(language);
    let builtin = match (language, base) {
        ("en", _) | (_, "en") => Some(key.english()),
        ("pt-BR", _) => Some(key.portuguese()),
        _ => None,
    };
    let text = manifest
        .override_text(language, key.name())
        .or_else(|| manifest.override_text(base, key.name()))
        .or(builtin)
        .unwrap_or(key.english());
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let end = after.find(|c: char| !(c.is_alphanumeric() || c == '_'));
        match end {
            Some(end) if end > 0 && after[end..].starts_with('}') => {
                let name = &after[..end];
                let value = params
                    .iter()
                    .find(|(param, _)| *param == name)
                    .map(|(_, value)| value.as_str())
                    .or(match name {
                        "name" => Some(manifest.name.as_str()),
                        "version" => Some(manifest.version.as_str()),
                        "publisher" => Some(manifest.publisher.as_deref().unwrap_or_default()),
                        _ => None,
                    });
                match value {
                    Some(value) => out.push_str(value),
                    None => out.push_str(&rest[open..open + end + 2]),
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample() -> Manifest {
        Manifest::parse(
            r##"{"name":"Acme Notes","version":"1.2.3","appId":"Acme.Notes","publisher":"Acme","description":"Notes","homepage":"https://acme.test",
            "executable":"AcmeNotes.exe","directory":"Acme Notes","shortcutName":"Acme Notes","languages":["en","pt-BR"],
            "options":{"directory":true,"language":true,"desktopShortcut":{"enabled":true,"default":true},"startup":{"enabled":false,"default":false,"args":[]},
            "launch":{"enabled":true,"default":true,"args":["--from-setup"]},"custom":[{"id":"sync","label":{"en":"Sync","pt-BR":"Sincronizar"},"default":true,"command":["--sync"],"undo":["--no-sync"]}]},
            "hooks":{"beforeInstall":[["--stop"]]},"previous":{"uninstallKeys":["Acme.Notes_is1"],"files":["unins000.exe"],"shortcuts":["Old.lnk"]},
            "protocols":["acmenotes"],"fileTypes":[{"ext":"acmenote","name":"Acme note"}],"strings":{"en":{"welcomeTitle":"Hello {name}"}},
            "accent":"#3366ff","files":[],"size":4096,"icon":true}"##,
        )
        .expect("the sample manifest")
    }

    #[test]
    fn the_manifest_setup_build_writes_reads_back() {
        let manifest = sample();
        assert_eq!(manifest.executable, "AcmeNotes.exe");
        assert_eq!(manifest.options.launch.args, ["--from-setup"]);
        assert_eq!(
            manifest.options.custom[0].command.as_deref(),
            Some(&["--sync".to_string()][..])
        );
        assert_eq!(manifest.hooks.before_install, [["--stop"]]);
        assert_eq!(manifest.previous.uninstall_keys, ["Acme.Notes_is1"]);
        assert_eq!(manifest.file_types[0].ext, "acmenote");
        assert_eq!(
            Manifest::parse(r#"{"name":"A"}"#).unwrap_err(),
            "setup manifest: languages are missing"
        );
        assert_eq!(
            Manifest::parse(r#"{"languages":["en"]}"#).unwrap_err(),
            "setup manifest: name is missing"
        );
        assert_eq!(
            Manifest::parse(r#"{"name":"A",}"#).unwrap_err(),
            "setup manifest: not JSON"
        );
        // Escapes, accents and a label by language, its languages in order as serde_json's map had them.
        let accented = Manifest::parse(
            r#"{"name":"Perif\u00e9ricos \"A\u00e7\u00e3o\" \ud83d\ude80","version":"2.0.0-\u03b2","appId":"Acme.Perif","executable":"Perif\u00e9ricos.exe",
            "directory":"Perif\u00e9ricos","shortcutName":"Perif\u00e9ricos","languages":["pt-BR","en"],
            "options":{"custom":[{"id":"a","label":{"pt-BR":"Sincronizar","en":"Sync"}}]},"protocols":["perif"],"name2":null}"#,
        )
        .unwrap();
        assert_eq!(
            (
                accented.name.as_str(),
                accented.version.as_str(),
                accented.executable.as_str()
            ),
            (
                "Perif\u{e9}ricos \"A\u{e7}\u{e3}o\" \u{1f680}",
                "2.0.0-\u{3b2}",
                "Perif\u{e9}ricos.exe"
            )
        );
        assert_eq!(
            accented.options.custom[0].label,
            Localized::ByLanguage(vec![
                ("en".into(), "Sync".into()),
                ("pt-BR".into(), "Sincronizar".into())
            ])
        );
        assert_eq!(accented.languages, ["pt-BR", "en"]);
    }

    #[test]
    fn texts_take_overrides_parameters_and_fall_back_to_english() {
        let manifest = sample();
        assert_eq!(
            setup_text(&manifest, "en", Key::WelcomeTitle, &[]),
            "Hello Acme Notes"
        );
        assert_eq!(
            setup_text(&manifest, "pt-BR", Key::WelcomeTitle, &[]),
            "Bem-vindo ao Acme Notes"
        );
        assert_eq!(
            setup_text(&manifest, "en-GB", Key::WelcomeTitle, &[]),
            "Hello Acme Notes"
        );
        assert_eq!(setup_text(&manifest, "de", Key::Next, &[]), "Next");
        assert_eq!(
            setup_text(&manifest, "en", Key::HookFailed, &[("code", "3".into())]),
            "Acme Notes reported a problem (exit code 3)."
        );
        assert_eq!(
            setup_text(&manifest, "en", Key::DirectoryInvalid, &[]),
            r"Enter a full folder path on this computer (for example C:\Users\you\Apps\Acme Notes)."
        );
        let mut unknown = manifest.clone();
        unknown.strings = vec![(
            "en".into(),
            vec![("next".into(), "{missing} {name}".into())],
        )];
        assert_eq!(
            setup_text(&unknown, "en", Key::Next, &[]),
            "{missing} Acme Notes"
        );
        assert_eq!(
            localized_text(Some(&manifest.options.custom[0].label), "pt-BR").as_deref(),
            Some("Sincronizar")
        );
        // As setup/manifest.ts `localizedText`: a base language does not find a regional one.
        assert_eq!(
            localized_text(Some(&manifest.options.custom[0].label), "pt").as_deref(),
            Some("Sync")
        );
        assert_eq!(
            localized_text(Some(&manifest.options.custom[0].label), "fr").as_deref(),
            Some("Sync")
        );
    }

    #[test]
    fn languages_sizes_and_folder_names_as_typescript() {
        let languages = vec!["en".to_string(), "pt-BR".to_string()];
        assert_eq!(pick_language(&languages, Some("pt_BR")), "pt-BR");
        assert_eq!(pick_language(&languages, Some("pt-PT")), "pt-BR");
        assert_eq!(pick_language(&languages, Some("de-DE")), "en");
        assert_eq!(pick_language(&languages, None), "en");
        assert_eq!(format_size(100), "1 KB");
        assert_eq!(format_size(4096), "4 KB");
        assert_eq!(format_size(1_310_720), "1.3 MB");
        assert_eq!(format_size(23_068_672), "22 MB");
        assert_eq!(install_folder_name(" Acme: Notes.. "), "Acme Notes");
        assert_eq!(install_folder_name("a  b\tc"), "a b c");
        assert_eq!(install_folder_name("<>"), "App");
    }

    /// setup/strings.ts's tables, but `publisher`, which the wizard does not show.
    #[test]
    fn the_texts_are_setup_strings_ts() {
        let source = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/core/setup/strings.ts"
        ))
        .expect("setup/strings.ts");
        let (english, portuguese) = source
            .split_once("\n  \"pt-BR\": {")
            .expect("the pt-BR table");
        let english = &english[english.find("\n  en: {").expect("the en table")..];
        for key in Key::ALL {
            for (table, text) in [(english, key.english()), (portuguese, key.portuguese())] {
                let line = format!(
                    "\n    {}: {},",
                    key.name(),
                    serde_json::to_string(text).unwrap()
                );
                assert!(table.contains(&line), "strings.ts lacks{line}");
            }
        }
        let keys = english
            .lines()
            .filter(|line| line.starts_with("    ") && line.contains(": "))
            .count();
        assert_eq!(keys, Key::ALL.len() + 1);
    }
}
