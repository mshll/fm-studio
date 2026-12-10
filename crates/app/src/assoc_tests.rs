use super::*;

const EXE: &str = r"C:\Apps\FM Studio\fm-studio.exe";

struct Root {
    path: String,
    key: RegKey,
}

impl Root {
    fn new(test: &str) -> Root {
        let path = format!(r"Software\FMStudioTest-{}-{test}", std::process::id());
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&path).unwrap();
        Root { path, key }
    }

    fn tree(&self) -> Vec<String> {
        let mut out = Vec::new();
        dump(&self.key, "", &mut out);
        out.sort();
        out
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        if let Err(e) = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.path) {
            eprintln!("could not delete test key {}: {e}", self.path);
        }
    }
}

fn dump(key: &RegKey, path: &str, out: &mut Vec<String>) {
    for (name, _) in key.enum_values().map(Result::unwrap) {
        let value: String = key.get_value(&name).unwrap();
        out.push(format!("{path}[{name}]={value}"));
    }
    for sub in key.enum_keys().map(Result::unwrap) {
        let child = format!(r"{path}\{sub}");
        out.push(child.clone());
        dump(&key.open_subkey(&sub).unwrap(), &child, out);
    }
}

fn expected() -> Vec<String> {
    let command = format!("\"{EXE}\" \"%1\"");
    let mut out = vec![
        r"\FMStudio.Audio".to_string(),
        r"\FMStudio.Audio[]=Audio file".to_string(),
        format!(r"\FMStudio.Audio[CreatedKeys]=Applications{}", EXTENSIONS.map(|e| format!("\n.{e}\n.{e}\\OpenWithProgids")).concat()),
        r"\FMStudio.Audio\DefaultIcon".to_string(),
        format!(r#"\FMStudio.Audio\DefaultIcon[]="{EXE}",0"#),
        r"\FMStudio.Audio\shell".to_string(),
        r"\FMStudio.Audio\shell\open".to_string(),
        r"\FMStudio.Audio\shell\open\command".to_string(),
        format!(r"\FMStudio.Audio\shell\open\command[]={command}"),
        r"\Applications".to_string(),
        r"\Applications\fm-studio.exe".to_string(),
        r"\Applications\fm-studio.exe[FriendlyAppName]=FM Studio".to_string(),
        r"\Applications\fm-studio.exe\shell".to_string(),
        r"\Applications\fm-studio.exe\shell\open".to_string(),
        r"\Applications\fm-studio.exe\shell\open\command".to_string(),
        format!(r"\Applications\fm-studio.exe\shell\open\command[]={command}"),
        r"\Applications\fm-studio.exe\SupportedTypes".to_string(),
    ];
    for ext in EXTENSIONS {
        out.push(format!(r"\Applications\fm-studio.exe\SupportedTypes[.{ext}]="));
        out.push(format!(r"\.{ext}"));
        out.push(format!(r"\.{ext}\OpenWithProgids"));
        out.push(format!(r"\.{ext}\OpenWithProgids[FMStudio.Audio]="));
    }
    out.sort();
    out
}

#[test]
fn register_writes_exactly_the_association_keys() {
    let root = Root::new("register");

    register_in(&root.key, Path::new(EXE)).unwrap();

    assert_eq!(root.tree(), expected());
}

#[test]
fn register_then_unregister_leaves_an_empty_root() {
    let root = Root::new("roundtrip");

    register_in(&root.key, Path::new(EXE)).unwrap();
    unregister_in(&root.key).unwrap();

    assert_eq!(root.tree(), Vec::<String>::new());
}

#[test]
fn registering_again_keeps_the_record_of_created_keys() {
    let root = Root::new("again");

    register_in(&root.key, Path::new(EXE)).unwrap();
    register_in(&root.key, Path::new(EXE)).unwrap();
    unregister_in(&root.key).unwrap();

    assert_eq!(root.tree(), Vec::<String>::new());
}

#[test]
fn unregister_keeps_an_existing_empty_open_with_key() {
    let root = Root::new("empty");
    root.key.create_subkey(r".wav\OpenWithProgids").unwrap();

    register_in(&root.key, Path::new(EXE)).unwrap();
    unregister_in(&root.key).unwrap();

    assert!(root.tree().contains(&r"\.wav\OpenWithProgids".to_string()));
}

#[test]
fn unregister_without_a_registration_succeeds() {
    let root = Root::new("idle");

    unregister_in(&root.key).unwrap();

    assert_eq!(root.tree(), Vec::<String>::new());
}

#[test]
fn unregister_keeps_another_apps_extension_data() {
    let root = Root::new("foreign");
    let (wav, _) = root.key.create_subkey(".wav").unwrap();
    wav.set_value("", &"Other.wav").unwrap();
    wav.create_subkey("OpenWithProgids").unwrap().0.set_value("Other.Audio", &"").unwrap();

    register_in(&root.key, Path::new(EXE)).unwrap();
    unregister_in(&root.key).unwrap();

    let wav: Vec<String> = root.tree().into_iter().filter(|k| k.starts_with(r"\.wav")).collect();
    assert_eq!(
        wav,
        vec![
            r"\.wav".to_string(),
            r"\.wav[]=Other.wav".to_string(),
            r"\.wav\OpenWithProgids".to_string(),
            r"\.wav\OpenWithProgids[Other.Audio]=".to_string()
        ]
    );
}

#[test]
fn reinstall_over_existing_keys_keeps_them_on_uninstall() {
    let root = Root::new("existing");
    let mut before = vec![r"\Applications".to_string()];
    root.key.create_subkey("Applications").unwrap();
    for ext in EXTENSIONS {
        root.key.create_subkey(format!(r".{ext}\OpenWithProgids")).unwrap();
        before.push(format!(r"\.{ext}"));
        before.push(format!(r"\.{ext}\OpenWithProgids"));
    }
    before.sort();

    register_in(&root.key, Path::new(EXE)).unwrap();
    register_in(&root.key, Path::new(EXE)).unwrap();
    unregister_in(&root.key).unwrap();

    assert_eq!(root.tree(), before);
}
