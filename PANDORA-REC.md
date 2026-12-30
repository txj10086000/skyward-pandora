# 小米 17 Pro（pandora）Skyward 0.6.1 recovery — 配置与产物记录

本文记 pandora 这条线（同一棵树兼服务 `devices/marble.toml` 的红米 Note 12 Turbo）。

## 设备

| 项 | 值 |
| --- | --- |
| 机型 | Xiaomi 17 Pro，代号 `pandora`，SM8850（第五代骁龙 8 至尊版） |
| 分区 | A/B，当前使用 a 槽；`recovery` 为独立分区（真机 `recovery_a` = `/dev/block/sde27`） |
| 骨架（stock） | 官方 **OS4.0.10.0.XBLCNXM**（Android 17）的 recovery 分区，SHA-256 `ac93e4ffa3f06b97e72e78aa6c6dba039854e5ca6769f2bbd51007d3ef8b7ef6` |
| 全量包 | `pandora-ota_full-OS4.0.10.0.XBLCNXM-user-17.0-2d898abc2b.zip` |
| 早期骨架 | rec-50 及以前用 OS4.0.4.0（`98aa593c…0852`）；OS4.0.6.0 的线刷包只在救砖时用过，不做骨架 |

## 改法约束（重要）

**`system/bin/recovery` 不能换。** 实测只有早期那份 12,638,240 B（SHA-256 前缀 `735aa8701b4af3dc`）能启动；任何重编出来的二进制（12,884,448 / 12,885,344 / 12,901,280 / 12,902,336 / 12,902,464）一律只进 fastboot，刷进去就不开机反应。

所以这条线上的新增功能，全部以 **ramdisk 内文件/脚本叠加**在能启动的那份二进制上，具体做法偏 `pandora-rec/repack_rec91.py`：拿上一条实测能启动的镜像当 BASE，只改/加 ramdisk 里的条目，不重打 cpio、不换打包器、不重编二进制。

## 设备程序的启动入口是 `device.toml` 的 `[[service]]`

以前的几次尝试都已定为无效，不要再走：

- 在 `system/etc/init/hw/init.rc` 里写 `service` + `class core` / `class default` / `on boot start`：静默无效。该文件确实被解析、`on boot` 确实执行（`write /dev/doubao-boot-marker` 能落盘 13 B），但服务就是不跑。
- 在 `/system/etc/init/*.rc` 里写 `service`：同样无效（那目录会被解析，但 service 不启）。
- SELinux：`getenforce` 是 `Permissive`，`su`/`shell`/不写 seclabel 三种写法无差别，不是原因。
- `dmesg` 里没有任何 doubao 相关报错。

真正的机制在源码：`crates/skyward/src/main.rs` 的 `bring_up()` 调 `services::start()`，把 `device.toml` 里所有 `[[service]]` 按顺序拉起；非 `oneshot` 的常驻并盯住（挂了 1 秒后重启）。字段：`path`/`args`/`libraries`/`oneshot`/`ready_property`/`ready_service`/`registers`/`ready_hardware_service`/`when`/`user`/`groups`/`capabilities`。写了 `user` 就必须写非空 `groups`，否则 `DeviceConfig::parse` 报错；`readied()` 会 `is_file()` 校验 `path`。

现 pandora 三条服务（顺序就是快慢）：

| # | 程序 | oneshot | 作用 |
| --- | --- | --- | --- |
| 1 | `/vendor/bin/init.kernel.post_boot.sh` | 是 | 厂包，交出集群调度、让空闲核降频 |
| 2 | `/skyward/root/adbfix.sh` | 是 | UDC 兜底（见下） |
| 3 | `/skyward/root/usbwatch.sh` | 否（常驼） | U 盘看门狗 |

## U 盘看门狗 `pandora-rec/usbwatch.sh`

诉求是「插上就能读写、拔了能卸载，不靠人工开菜单」。v3 两个模式：

- **被动（默认）**：不抢端口、不动 adb/MTP。只干两件：`/mnt/usb` 被挂成只读就 `mount -o remount,rw`；源设备没了就 `umount -l`。
- **主动**（存在 `/skyward/root/usbwatch.active` 或 `/tmp/usb-watch.mode` = `active`）：把 OTG 口切到 host（写 `/sys/class/usb_role/a600000.ssusb-role-switch/role`）并自己挂 rw（`mount -o rw` → `-t exfat` → `-t vfat`）。这个模式会占掉 adb/MTP 那个口，默认不开。

盘探测只认 sysfs `device` 链里带 `usb` 的 `sd[a-z][0-9]`：`sda1`/`sdb1` 是机器内部 UFS，早先版本会误挂。

状态目录按 `/skyward/run` → `/dev/doubao` → `/tmp/doubao` 取第一个可写的；pid 另投降 `/tmp/usb-watch.pid`；日志 `usb-watch.log`。`status` 子命令故意排在单实例检查之前，不然守护在跑时一点输出都没有。

实机验证过的两行日志：

```
21:14:14 盘在（/dev/block/sda1）但没挂载；被动模式等 Skyward 挂它
21:21:44 /dev/block/sdg1 被挂成只读，已抢回 rw
```

## adb：审计时补的四处

完整的那部分（`configfs` 路径）：`init.recovery.qcom.rc` 在 `on init` 设 `sys.usb.configfs 1`；`service adbd /system/bin/adbd --root_seclabel=u:r:su:s0 --device_banner=recovery`；`on fs` 挂 `/dev/usb-ffs/adb`（`uid=2000,gid=2000`）；建 g1/`ffs.adb`/`ffs.fastboot`/`configs/b.1`；`sys.usb.config=adb && ffs.ready=1 && configfs=1` 绑定 f1 + `idProduct 0x4E11` + 写 UDC；`cond_disable` 置 0；`adb → start adbd`；`service.adb.root=1 → restart adbd`；`prop.default` 里 `ro.adb.secure=0`、`ro.debuggable=1`（recovery 免认证）；sepolicy 里 `su` 类型、`adbd_*` 标签齐全。

四处不完整及修法（均已进 rec-91）：

| 缺口 | 修法 |
| --- | --- |
| `/adb_keys` 是悬空符号链（指向 ramdisk 不存在的 `/product/etc/security/adb_keys`），靠 `ro.adb.secure=0` 兜底 | 换成真实空文件 `0644`；以后 `secure` 变 1 也不会满屏 `unauthorized` |
| `mtp,adb`/`mtp` 只有 `configfs=1` 分支，`configfs=0` 时无任何动作 | `skyward-mtp.rc` 补 `on fs && configfs=0` 建/挂 `/dev/usb-ffs/mtp`，以及 `mtp,adb → 4EE2`、`mtp → 4EE1` 两条 `android_usb` 绑定 |
| UDC 完全依赖 `ro.boot.usbcontroller`，为空时 `write .../UDC ""` 失败，adb 完全不出现 | 新增 `adbfix.sh`（960–980 B 的 oneshot 服务，排在看门狗前）；只在空时取 `/sys/class/udc` 里唯一一个，多个就不猜 |
| `on fs` 里 chmod 了 vold/logcat/logd/servicemanager/hwservicemanager，独独没 chmod adbd | `init.rc` 补 `chmod 0755 /system/bin/adbd` |

另：`service adbd` 是 `disabled`，必须有人写 `sys.usb.config`（正常由界面里切 adb 时写；现场可 `setprop sys.usb.config adb`）。`init.recovery.hardware.rc` 为 0 字节是官方骨架就这样。

真机验过的一段（按此顺序看）：`getprop sys.usb.controller` → `a600000.dwc3`；`ls /sys/class/udc` 同名；`getprop init.svc.adbd` → `running`；`getprop sys.usb.state` → `adb`。注意 `adb devices` 只能在电脑上跑，在手机自己的终端里永远是空列表。

## 构建与打包

- 全量构建同 `MARBLE-REC.md`，`--config devices/pandora.toml`、`--stock` 换 4.0.10 的 recovery 分区镜像。
- 上机后的微调不再重编，走 `pandora-rec/repack_rec91.py` 那条：RAMDISK 是 LZ4 legacy 8 MiB 块（magic `02 21 4C 18`），重拼后改 `boot.img` 头里的 ramdisk_size（偏移 12），按 4 KiB 对齐，末尾重写 vbmeta 的 `image_size`（vbmeta + 272），最后 64 B 是 `AVBf` 尾部。VM 上没有 `cpio`/`lz4` 命令行，全部 python `lz4.block` + 手写 070701 newc 头。

## 已交付产物（本机保留，未进 Git）

镜像全部 104,857,600 B，刷写只碰 `recovery_a`。

| 文件 | SHA-256（全或前/后） | 说明 |
| --- | --- | --- |
| `doubao-rec-91-pandora-adb-complete.img` | `9796ad3baa0b3539b1dc4fed64509b607f9eb9dd4f95fdc7846cfd83d65bc942` | 4.0.10 骨架 + U 盘看门狗 + adb 四处补全（当前最新，已上机） |
| `doubao-rec-90-…-usbonly.img` | `869dce9e…26cb` | 盘探测只认 USB 设备（sda1/sdb1 不再误挂） |
| `doubao-rec-89-…-statusfix.img` | `998b6aa6…23f6` | `status` 提到单实例检查前 |
| `doubao-rec-88-…-deviceservice.img` | `0430b259…907c` | 首次走 `device.toml [[service]]` 成功（pid 571） |
| `doubao-rec-87-…-sedomain.img` | `4b0f7d6b…4691` | 三个 SELinux 域探针（已排除 SELinux） |
| `doubao-rec-86-…-multipath.img` | `4eb2b64d…5ffd` | 三条自启路径 + boot marker（证明 init.rc 被解析但不启 service） |
| `doubao-rec-83-…-wlan.img` | `b36d87ca…c498f` | 双模式看门狗雏形 |
| `doubao-rec-50-pandora-pages.img` | `22cb1c4dfe76f611b75b72a5e25db0883a016467f763350fb32f4df81d1c0bf4` | 4.0.4 骨架，应用页分页版（旧主版本） |
| `doubao-rec-46-0549-410-wlan.img` | `9c5b81ec1b153effcdc9b1712b16e2f33658b93067d7272be188ed23f936cfb6` | 0.5.49 线定案版（回退基线） |

## 刷入与回滚

系统侧有 root 时，用 dd，不用电脑 fastboot：

```sh
dd if=/sdcard/Download/Doubao/doubao-rec-91-pandora-adb-complete.img of=/dev/block/by-name/recovery_a bs=4M
sync
```

回读校验：`dd if=/dev/block/by-name/recovery_a bs=4M count=25 | sha256sum`。

只碰 `recovery_a`，不动 boot / vbmeta / super，所以刷错了一条也能进 fastboot 重刷。

## 备注

- 0.6.1 闭源界面内嵌不进 KernelSU Next 管理页，ramdisk 里也没有 `ksud`/KSU Manager，模块管理用交互式 shell 菜单（列模块、按编号 disable/enable/remove、看 module.prop），放 recovery 终端里跑。
- `[stock]` 段只被 `skyward-pack` 读，运行时不读，改它不影响已刷镜像行为。
- 给 recovery 加模块脚本后，cpio 里的权限必须是 `0o100755`，否则真机上直接 `Permission denied`。
