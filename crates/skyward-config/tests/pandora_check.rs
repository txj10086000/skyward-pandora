#[test]
fn pandora_parses() {
    let cfg = skyward_config::DeviceConfig::parse(include_str!("../../../devices/pandora.toml")).unwrap();
    let wlan = cfg.wlan.unwrap();
    assert_eq!(wlan.modules, ["rfkill", "qca_cld3_peach_v2"]);
    assert_eq!(wlan.firmware.len(), 2);
    assert_eq!(wlan.firmware[0].name, "wlan/qca_cld/peach_v2/WCNSS_qcom_cfg.ini");
    assert_eq!(wlan.firmware[1].optional, true);
    println!("ok {:?}", wlan.firmware.iter().map(|f| (&f.name, f.partition.clone())).collect::<Vec<_>>());
}
