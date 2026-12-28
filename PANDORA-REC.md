# 小米 17 Pro（pandora）Skyward 0.6.1 recovery — 配置与产物记录

同一棵树同时服务两台机：`devices/marble.toml`（红米 Note 12 Turbo）与 `devices/pandora.toml`（小米 17 Pro）。本文只记 pandora 这条线。

## 设备

| 项 | 值 |
| --- | --- |
| 机型 | Xiaomi 17 Pro，代号 `pandora`，SM8850（第五代骁龙 8 至尊版） |
| 分区 | A/B，当前使用 a 槽；`recovery` 独立分区 |
| 骨架（stock） | 官方 **OS4.0.4.0.XBLCNXM**（Android 17）的 recovery 分区，SHA-256 `98aa593c95e9cd3a79f9cbd95f49e240f9dda482640083a3e89ff4d3164d0852` |
| 全量包 | `pandora-ota_full-OS4.0.4.0.XBLCNXM-user-17.0-8b5f4d5781.zip` |

## 相对上游 0.6.1 对 pandora 的改动

`devices/pandora.toml`（+27 行）：

- `[wlan] firmware`：`qca_cld3_peach_v2` 的 `WCNSS_qcom_cfg.ini` 取 `/vendor/etc/wifi/peach_v2/` 下的那份；`wlan_mac.bin` 从 `persist` 分区取，`optional = true`（新机还没有也能起）。
- `[backup] efs`：`modemst1, modemst2, fsg, fsc, persist, modem_a, modem_b, modemfirmware_a, modemfirmware_b`。
- `[backup] data_skipped`：`tzstorage / qtee / mitee / goodix / fingerprint / fpdata / mi_fp` 等随安全世界联动的目录，回写旧副本会打不开。
- `[haptics]`：resonance 读 `/sys/class/qcom-haptics/lra_frequency_hz`，strength 0.25–0.75。

源码侧（与 marble 共用，均在第二个 commit 内）：

- `crates/skyward/src/{apps,charge_control,modules,wireless}.rs` 新增；`ui.rs / input.rs / main.rs / wlan.rs` 改动。
- `crates/skyward-ui/src/{apps,modules}.rs` 新增；`app/{act,mod,prefs,split,state}.rs`、`pages.rs`、`settings.rs`、`locales/*.toml` 改动。
- 结果：充电页有实时读数（电量/电压/电流/功率/温度）；备份页含 modem 与 modemfirmware；无线页可看/连网；应用页支持列表与分页，可看详情、卸载。

## 构建

与 `MARBLE-REC.md` 同一套命令，把 `--config` 换成 `devices/pandora.toml`、`--stock` 换成 OS4.0.4.0 的 recovery 分区镜像即可。`build.sh` / `build-sysinit.sh` 就是这条线用的。

## 已交付产物（本机保留，未进 Git）

| 文件 | 大小 | SHA-256 | 说明 |
| --- | --- | --- | --- |
| `doubao-rec-22-pandora-061.img` | 104,857,600 B | `559c38b22ea4228e977267ea0aaf273cd057204a1ab8f37bc9fad0e2e2b017d2` | 0.6.1 + pandora 单机型首版 |
| `doubao-rec-50-pandora-pages.img` | 104,857,600 B | `22cb1c4dfe76f611b75b72a5e25db0883a016467f763350fb32f4df81d1c0bf4` | 应用页分页版（当前最新，已实机确认翻页行出现） |
| `doubao-rec-46-0549-410-wlan.img` | 104,857,600 B | `9c5b81ec1b153effcdc9b1712b16e2f33658b93067d7272be188ed23f936cfb6` | 0.5.49 线的定案版（4.10 骨架 + wlan），已收尾不再改 |

刷入与回滚只碰 recovery 分区（a 槽），不动 boot / vbmeta / super：

```sh
fastboot flash recovery_a doubao-rec-50-pandora-pages.img
fastboot reboot recovery
```

## 备注

- 0.6.1 闭源界面无法内嵌 KernelSU Next 管理页、ramdisk 里也没有 `ksud` / KSU Manager，模块管理改用交互式 shell 菜单脚本（列模块、按编号 disable/enable/remove、看 module.prop），放 recovery 终端里跑。
- 0.5.x 自带模块管理、快充、U 盘、MTP 等功能，已按需迁到 0.6.1；0.5.49 线（rec-44/45/46）保留原样作为回退基线。
- `[stock]` 段只被 `skyward-pack` 读取，运行时不读，所以改它不影响已刷镜像行为。
