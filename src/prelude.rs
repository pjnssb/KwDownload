//! 公共依赖导入：各模块通过 `use crate::prelude::*;` 复用。
//!
//! 这里集中导出第三方 crate 的常用导入，以及本项目跨模块共享的公开项，
//! 使业务模块只需一行 `use crate::prelude::*;` 即可开始编写。

pub(crate) use ::axum::{
    body::Body,
    extract::{Query, State},
    http::{header, Method, StatusCode},
    response::{Html, IntoResponse, Json, Response},
};
pub(crate) use base64::Engine as _;
pub(crate) use cipher::block_padding::Pkcs7;
pub(crate) use cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
pub(crate) use clap::{Parser, Subcommand};
pub(crate) use flate2::read::{GzDecoder, ZlibDecoder};
pub(crate) use futures_util::StreamExt;
pub(crate) use lofty::config::WriteOptions;
pub(crate) use lofty::file::{AudioFile, TaggedFileExt};
pub(crate) use lofty::probe::Probe;
pub(crate) use lofty::tag::{ItemKey, ItemValue, Tag, TagItem, TagType};
pub(crate) use md5::{Digest, Md5};
pub(crate) use num_bigint::BigUint;
pub(crate) use qrcode::render::svg;
pub(crate) use qrcode::QrCode;
pub(crate) use rand::Rng;
pub(crate) use regex::Regex;
pub(crate) use rsa::pkcs8::DecodePublicKey;
pub(crate) use rsa::traits::PublicKeyParts;
pub(crate) use rsa::{Pkcs1v15Encrypt, RsaPublicKey};
pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use serde_json::{json, Value};
pub(crate) use sha2::Sha256;
pub(crate) use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Component, Path, PathBuf},
    sync::{Arc, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(crate) use crate::model::AppState;
