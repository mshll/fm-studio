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
