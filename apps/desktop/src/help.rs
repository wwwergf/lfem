//! 界面里专有名词旁的「?」词条：点击后以弹窗显示名词解释。
//! 用固定下标（`T_*` 常量）引用，所有文案集中在此处便于维护。

#![allow(dead_code)]

use crate::i18n::ts;

pub struct Term {
    pub title: &'static str,
    pub body: &'static str,
}

pub const T_MODE_SYM: usize = 0;
pub const T_MODE_ASYM: usize = 1;
pub const T_MODE_HYBRID: usize = 2;
pub const T_FORMAT: usize = 3;
pub const T_OPENPGP: usize = 4;
pub const T_AES_GCM: usize = 5;
pub const T_PGP_SYM: usize = 6;
pub const T_RSA_OAEP: usize = 7;
pub const T_ECDH_P256: usize = 8;
pub const T_PASSPHRASE: usize = 9;
pub const T_RECIPIENT_KEY: usize = 10;
pub const T_PRIVATE_KEY: usize = 11;
pub const T_PRIVATE_KEY_PASS: usize = 12;
pub const T_KDF: usize = 13;
pub const T_COMPRESS: usize = 14;
pub const T_CHUNK: usize = 15;
pub const T_ARMOR: usize = 16;
pub const T_UNIQUE_NAME: usize = 17;
pub const T_SIGN: usize = 18;
pub const T_VERIFY: usize = 19;
pub const T_HASH: usize = 20;
pub const T_MERKLE: usize = 21;
pub const T_CHECK: usize = 22;
pub const T_KEYGEN: usize = 23;
pub const T_VAULT: usize = 24;
pub const T_AUTOLOCK: usize = 25;
pub const T_OS_KEK: usize = 26;
pub const T_AUDIT: usize = 27;
pub const T_LOG: usize = 28;
pub const T_WEBAUTHN: usize = 29;

/// 词条总数（目录 / aria 用）。
pub fn term_count() -> usize {
    30
}

/// 取第 i 个词条（按当前语言实时取值；越界返回 None）。
pub fn term(i: usize) -> Option<Term> {
    let keys: [(&'static str, &'static str); 30] = [
        ("help.t0.title", "help.t0.body"),
        ("help.t1.title", "help.t1.body"),
        ("help.t2.title", "help.t2.body"),
        ("help.t3.title", "help.t3.body"),
        ("help.t4.title", "help.t4.body"),
        ("help.t5.title", "help.t5.body"),
        ("help.t6.title", "help.t6.body"),
        ("help.t7.title", "help.t7.body"),
        ("help.t8.title", "help.t8.body"),
        ("help.t9.title", "help.t9.body"),
        ("help.t10.title", "help.t10.body"),
        ("help.t11.title", "help.t11.body"),
        ("help.t12.title", "help.t12.body"),
        ("help.t13.title", "help.t13.body"),
        ("help.t14.title", "help.t14.body"),
        ("help.t15.title", "help.t15.body"),
        ("help.t16.title", "help.t16.body"),
        ("help.t17.title", "help.t17.body"),
        ("help.t18.title", "help.t18.body"),
        ("help.t19.title", "help.t19.body"),
        ("help.t20.title", "help.t20.body"),
        ("help.t21.title", "help.t21.body"),
        ("help.t22.title", "help.t22.body"),
        ("help.t23.title", "help.t23.body"),
        ("help.t24.title", "help.t24.body"),
        ("help.t25.title", "help.t25.body"),
        ("help.t26.title", "help.t26.body"),
        ("help.t27.title", "help.t27.body"),
        ("help.t28.title", "help.t28.body"),
        ("help.t29.title", "help.t29.body"),
    ];
    let (tk, bk) = keys.get(i)?;
    Some(Term { title: ts(tk), body: ts(bk) })
}
