#!/usr/bin/env python3
# rec-91 = rec-90 + 补 adb 的四处不完整：
#   1) /adb_keys 由悬空符号链接换成真实空文件（0644）
#   2) skyward-mtp.rc 补 configfs=0（legacy）的 mtp / mtp,adb 分支与其 ffs 挂载
#   3) 新增 /skyward/root/adbfix.sh + device.toml oneshot 服务：UDC 空时兜底
#   4) init.rc 的 on fs 补一句 chmod 0755 /system/bin/adbd
#
# 这是当时原样跑过的那份，BASE / OUT / D 三个路径要按自己的机器改。
# 思路：不重新打 cpio、不换打包器，直接把上一条实测能启动的镜像当 BASE，
# 只改 ramdisk 里那几个条目，再拼回 LZ4 legacy 8 MiB 块与末尾 vbmeta。
import hashlib, struct
import lz4.block

BASE='/path/to/doubao-rec-90-pandora-usbwatch-usbonly.img'
OUT ='/path/to/doubao-rec-91-pandora-adb-complete.img'
D='/path/to/pandora-usbwatch'
PART=104857600; FOOTER_AT=PART-64; BLOCK=8*1024*1024

def read_img(p):
    d=open(p,'rb').read(); ks,rs=struct.unpack_from('<II',d,8)
    assert d[:8]==b'ANDROID!' and ks==0 and len(d)==PART,p; return d,rs
def cpio_of(d,rs):
    seg=d[4096:4096+rs]; off,ch=4,[]
    while off+4<=len(seg):
        c=struct.unpack_from('<I',seg,off)[0]; off+=4
        if c==0: break
        ch.append(lz4.block.decompress(seg[off:off+c],uncompressed_size=BLOCK)); off+=c
    return b''.join(ch)
def parse(raw):
    ents,tr,p=[],b'',0
    while p+110<=len(raw):
        if raw[p:p+6]!=b'070701': break
        h=raw[p:p+110]; v=[int(h[6+8*i:14+8*i],16) for i in range(13)]
        nm=raw[p+110:p+110+v[11]].rstrip(b'\0').decode('utf-8','replace')
        ds=(p+110+v[11]+3)&~3; bd=raw[ds:ds+v[6]]
        if nm=='TRAILER!!!': tr=raw[p:ds+v[6]]; break
        ents.append(dict(hdr=bytearray(h),name=nm,ns=v[11],data=bd)); p=(ds+v[6]+3)&~3
    return ents,tr
def entry(ino,mode,nlink,name,data):
    ns=len(name.encode())+1
    vals=[ino,mode,0,0,nlink,0,len(data),0,0,0,0,ns,0]
    return dict(hdr=bytearray(b'070701'+b''.join(b'%08x'%v for v in vals)),name=name,ns=ns,data=data)
def setsize(e,n): e['hdr'][6+8*6:14+8*6]=f'{n:08X}'.encode()
def setmode(e,m): e['hdr'][6+8*1:14+8*1]=f'{m:08X}'.encode()

base,rs=read_img(BASE); ents,tr=parse(cpio_of(base,rs))
print(f'[*] 底子 rec-90: {len(ents)} 条目')

MTP_LEGACY='''
# 豆包补：configfs=0（legacy）下的文件传输组合。
# 原来这里只有 configfs=1 的分支，sys.usb.configfs 一旦为 0，
# mtp 与 mtp,adb 两个组合就没有任何动作，只剩 adb-only。
on fs && property:sys.usb.configfs=0
    mkdir /dev/usb-ffs/mtp 0770 root root
    mount functionfs mtp /dev/usb-ffs/mtp rmode=0770,fmode=0660,uid=0,gid=0

on property:sys.usb.config=mtp,adb && property:sys.usb.configfs=0
    write /sys/class/android_usb/android0/idProduct 4EE2
    write /sys/class/android_usb/android0/functions mtp,adb
    write /sys/class/android_usb/android0/enable 1
    setprop sys.usb.state ${sys.usb.config}

on property:sys.usb.config=mtp && property:sys.usb.configfs=0
    write /sys/class/android_usb/android0/idProduct 4EE1
    write /sys/class/android_usb/android0/functions mtp
    write /sys/class/android_usb/android0/enable 1
    setprop sys.usb.state ${sys.usb.config}
'''.encode()

ADBFIX_SVC='''# 豆包：UDC 兜底。放在看门狗前面，oneshot，跑完才轮到下一个。
[[service]]
path = "/system/bin/sh"
args = ["/skyward/root/adbfix.sh"]
libraries = ["/system/lib64", "/vendor/lib64"]
oneshot = true
user = "root"
groups = ["root", "system"]

'''.encode()

adbfix=open(f'{D}/adbfix.sh','rb').read()
hit=0
for e in ents:
    n=e['name']
    if n=='adb_keys':
        print(f'[+] adb_keys: 符号链接({e["data"]!r}) -> 真实空文件 0644')
        e['data']=b''; setmode(e,0o100644); setsize(e,0); hit+=1
    elif n=='system/etc/init/skyward-mtp.rc':
        old=e['data']; assert b'configfs=0' not in old
        new=old.rstrip(b'\n')+b'\n'+MTP_LEGACY
        print(f'[+] skyward-mtp.rc: {len(old):,} -> {len(new):,} B（补 legacy 分支）')
        e['data']=new; setsize(e,len(new)); hit+=1
    elif n=='skyward/device.toml':
        old=e['data']; assert b'adbfix.sh' not in old and b'usbwatch.sh' in old
        i=old.index(b'# \xe8\xb1\x86\xe5\x8c\x85\xef\xbc\x9aU \xe7\x9b\x98\xe7\x9c\x8b\xe9\x97\xa8\xe7\x8b\x97')
        new=old[:i]+ADBFIX_SVC+old[i:]
        print(f'[+] device.toml: {len(old):,} -> {len(new):,} B（adbfix 排在 usbwatch 前）')
        e['data']=new; setsize(e,len(new)); hit+=1
    elif n=='system/etc/init/hw/init.rc':
        old=e['data']
        anchor=b'    chmod 0755 /system/bin/hwservicemanager\n'
        assert anchor in old and b'/system/bin/adbd\n' not in old
        new=old.replace(anchor, anchor+b'    chmod 0755 /system/bin/adbd\n')
        print(f'[+] init.rc: {len(old):,} -> {len(new):,} B（+chmod adbd）')
        e['data']=new; setsize(e,len(new)); hit+=1
assert hit==4, hit

ents.append(entry(9401, 0o100755, 1, 'skyward/root/adbfix.sh', adbfix))
print(f'[+] 新增 skyward/root/adbfix.sh {len(adbfix)} B')

o=bytearray()
for e in ents:
    o+=bytes(e['hdr'])+e['name'].encode()+b'\0'
    o+=b'\0'*((4-(len(e['hdr'])+e['ns'])%4)%4)+e['data']+b'\0'*((4-len(e['data'])%4)%4)
o+=tr; cpio_new=bytes(o)
comp=b'\x02\x21\x4c\x18'
for i in range(0,len(cpio_new),BLOCK):
    c=lz4.block.compress(cpio_new[i:i+BLOCK],mode='high_compression',compression=12,store_size=False)
    comp+=struct.pack('<I',len(c))+c
comp+=struct.pack('<I',0)
orig,voff,vsz=struct.unpack('>QQQ',base[-64:][12:36])
vb=bytearray(base[voff:voff+vsz]); assert struct.unpack('>Q',vb[272:280])[0]==orig
hdr=bytearray(base[:4096]); struct.pack_into('<I',hdr,12,len(comp))
out=bytes(hdr)+comp; nv=(len(out)+4095)&~4095
img=bytearray(out)+b'\0'*(nv-len(out)); struct.pack_into('>Q',vb,272,nv); img+=bytes(vb)
img+=b'\0'*(FOOTER_AT-len(img))
img+=b'AVBf'+struct.pack('>II',1,0)+struct.pack('>QQQ',nv,nv,vsz)+b'\0'*28
assert len(img)==PART
open(OUT,'wb').write(bytes(img))
print('[+] 输出',OUT); print('    sha256',hashlib.sha256(bytes(img)).hexdigest())
d2,rs2=read_img(OUT); e2,_=parse(cpio_of(d2,rs2))
print('    条目',len(e2))
for n in ['adb_keys','system/bin/recovery','system/bin/adbd','skyward/root/adbfix.sh','skyward/root/usbwatch.sh','skyward/device.toml','system/etc/init/skyward-mtp.rc','system/etc/init/hw/init.rc']:
    for x in e2:
        if x['name']==n:
            print(f'    {n:38s} {len(x["data"]):>9,} {hashlib.sha256(x["data"]).hexdigest()[:14]} {oct(int(bytes(x["hdr"][14:22]),16))}')
            if n=='skyward/device.toml': open('/tmp/t2.toml','wb').write(x['data'])
