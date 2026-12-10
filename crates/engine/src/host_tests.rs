use super::*;

#[test]
fn system_is_the_default_and_listed_first() {
    assert_eq!(AudioHost::default(), AudioHost::System);
    assert_eq!(AudioHost::available().first(), Some(&AudioHost::System));
}

#[test]
fn hosts_are_named_for_the_user() {
    assert_eq!(AudioHost::Asio.name(), "ASIO");
    assert_eq!(AudioHost::System.name(), SYSTEM_NAME);
}

#[test]
fn hosts_store_as_lowercase_words() {
    assert_eq!(serde_json::to_string(&AudioHost::Asio).unwrap(), "\"asio\"");
    assert_eq!(serde_json::from_str::<AudioHost>("\"system\"").unwrap(), AudioHost::System);
}

#[cfg(not(all(windows, feature = "asio")))]
#[test]
fn without_asio_support_only_the_system_host_is_offered() {
    assert_eq!(AudioHost::available(), vec![AudioHost::System]);
}

#[cfg(not(all(windows, feature = "asio")))]
#[test]
fn an_unavailable_host_falls_back_to_the_system_host() {
    assert_eq!(AudioHost::Asio.cpal().id(), cpal::default_host().id());
}

#[test]
fn opening_asio_names_it_in_the_driver_marker_only_while_it_opens() {
    let dir = std::env::temp_dir().join(format!("fm-studio-driver-marker-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("audio-opening.txt");
    set_driver_marker(Some(marker.clone()));

    let asio = AudioHost::Asio.opening(|| std::fs::read_to_string(&marker).ok());
    let system = AudioHost::System.opening(|| marker.exists());

    set_driver_marker(None);
    assert_eq!(asio.as_deref(), Some("ASIO\n"));
    assert!(!system);
    assert!(!marker.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}
