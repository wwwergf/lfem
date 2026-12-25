//! 分块增量哈希 + Merkle 树（RFC 6962 风格域分离）。
//!
//! 哈希按叶分块、流式上卷，不整文件读入内存：
//! - 叶子：`SHA256(0x00 || u64le(len(leaf)) || leaf)`，叶大小默认 1 MiB，可任意配置
//! - 内部节点：`SHA256(0x01 || left || right)`，奇数节点直接上提（不复制）
//! - 内存：O(log N)（栈式上卷）；需要包含证明时也仍是 O(log N)
//! - 全程无整文件驻留，因此没有 256MB 之类的尺寸上限

use crate::error::Result;
use crate::stream::{CancelToken, Tracker};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;

pub const DEFAULT_LEAF_SIZE: usize = 1 << 20;
pub const MIN_LEAF_SIZE: usize = 1;
pub const MAX_LEAF_SIZE: usize = 64 << 20;

pub fn leaf_hash(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update([0x00u8]);
    h.update((data.len() as u64).to_le_bytes());
    h.update(data);
    h.finalize().into()
}

pub fn node_hash(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update([0x01u8]);
    h.update(left);
    h.update(right);
    h.finalize().into()
}

/// 空输入（0 个叶子）的根：域分离常量，避免与单叶子空数据混淆
pub fn empty_root() -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"LFEM-MERKLE-V1/EMPTY");
    h.finalize().into()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofStep {
    /// 兄弟节点哈希（hex）
    pub sibling: String,
    /// true 表示兄弟在左（当前节点是右孩子）
    pub sibling_is_left: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MerkleProof {
    pub index: u64,
    pub leaf_size: u64,
    pub leaves: u64,
    pub steps: Vec<ProofStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MerkleDigest {
    pub alg: String,
    pub root: String,
    pub leaf_size: u64,
    pub leaves: u64,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proof: Option<MerkleProof>,
}

#[derive(Clone, Debug)]
struct Node {
    level: u32,
    first_leaf: u64,
    leaves: u64,
    hash: [u8; 32],
}

impl Node {
    fn contains(&self, idx: u64) -> bool {
        idx >= self.first_leaf && idx < self.first_leaf + self.leaves
    }
}

fn combine(left: &Node, right: &Node, witness: Option<u64>) -> (Node, Option<ProofStep>) {
    // 注意：finish 折叠时左子树可能比右子树大（RFC 6962 的左完备树），两边 level 不一定相等
    debug_assert_eq!(left.first_leaf + left.leaves, right.first_leaf);
    let merged = Node {
        level: left.level.max(right.level) + 1,
        first_leaf: left.first_leaf,
        leaves: left.leaves + right.leaves,
        hash: node_hash(&left.hash, &right.hash),
    };
    let step = witness.and_then(|w| {
        if left.contains(w) {
            Some(ProofStep { sibling: hex::encode(right.hash), sibling_is_left: false })
        } else if right.contains(w) {
            Some(ProofStep { sibling: hex::encode(left.hash), sibling_is_left: true })
        } else {
            None
        }
    });
    (merged, step)
}

/// 流式 Merkle 哈希器。`update` 可任意切分输入（不必按叶对齐）。
pub struct MerkleStream {
    leaf_size: usize,
    buf: Vec<u8>,
    total: u64,
    leaves: u64,
    stack: Vec<Node>,
    witness: Option<u64>,
    proof: Vec<ProofStep>,
}

impl MerkleStream {
    pub fn new(leaf_size: usize) -> Self {
        Self::with_witness(leaf_size, None)
    }

    /// 同时为第 `index` 个叶子生成包含证明（index 越界时 finish 仍能出根，只是 proof 为 None 报错）
    pub fn with_witness(leaf_size: usize, witness: Option<u64>) -> Self {
        let leaf_size = leaf_size.clamp(MIN_LEAF_SIZE, MAX_LEAF_SIZE);
        MerkleStream {
            leaf_size,
            buf: Vec::with_capacity(leaf_size.min(1 << 20)),
            total: 0,
            leaves: 0,
            stack: Vec::new(),
            witness,
            proof: Vec::new(),
        }
    }

    fn push_leaf(&mut self, data: &[u8]) {
        let mut node = Node { level: 0, first_leaf: self.leaves, leaves: 1, hash: leaf_hash(data) };
        self.leaves += 1;
        while let Some(top) = self.stack.last() {
            if top.level != node.level {
                break;
            }
            let left = self.stack.pop().expect("checked last()");
            let (merged, step) = combine(&left, &node, self.witness);
            if let Some(s) = step {
                self.proof.push(s);
            }
            node = merged;
        }
        self.stack.push(node);
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total += data.len() as u64;
        while !data.is_empty() {
            let room = self.leaf_size - self.buf.len();
            let take = room.min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() == self.leaf_size {
                let leaf = std::mem::take(&mut self.buf);
                self.push_leaf(&leaf);
                // 复用分配，避免每叶一次大分配
                self.buf = leaf;
                self.buf.clear();
            }
        }
    }

    pub fn bytes_processed(&self) -> u64 {
        self.total
    }

    pub fn finish(mut self) -> Result<MerkleDigest> {
        if let Some(w) = self.witness {
            if w >= self.leaves + if self.buf.is_empty() { 0 } else { 1 } {
                return Err(crate::err!(Usage, "证明索引 {w} 超出叶子总数"));
            }
        }
        if !self.buf.is_empty() {
            let leaf = std::mem::take(&mut self.buf);
            self.push_leaf(&leaf);
        }
        let leaf_count = self.leaves;
        let root = if self.stack.is_empty() {
            empty_root()
        } else {
            let mut acc = self.stack.pop().expect("non-empty");
            while let Some(left) = self.stack.pop() {
                let (merged, step) = combine(&left, &acc, self.witness);
                if let Some(s) = step {
                    self.proof.push(s);
                }
                acc = merged;
            }
            acc.hash
        };
        let proof = self.witness.map(|idx| MerkleProof {
            index: idx,
            leaf_size: self.leaf_size as u64,
            leaves: leaf_count,
            steps: self.proof.clone(),
        });
        Ok(MerkleDigest {
            alg: "merkle-sha256-v1".into(),
            root: hex::encode(root),
            leaf_size: self.leaf_size as u64,
            leaves: leaf_count,
            size: self.total,
            proof,
        })
    }
}

/// Merkle 包含证明的最大步数：2^64 叶已远超实际文件规模，用于阻断无界 proof 的 CPU 放大。
pub const MAX_PROOF_STEPS: usize = 64;

/// 校验包含证明：`leaf` 为对应叶子的原始数据（长度 ≤ leaf_size；非末叶必须恰为 leaf_size）。
pub fn verify_inclusion(root_hex: &str, leaf: &[u8], proof: &MerkleProof) -> Result<bool> {
    let root = hex::decode(root_hex).map_err(|_| crate::err!(Format, "Merkle 根不是合法 hex"))?;
    if root.len() != 32 || proof.index >= proof.leaves {
        return Ok(false);
    }
    // L-01：leaf_size=0 会跳过全部长度约束（域分离弱化），且 steps 无界会造成 CPU 放大，均直接拒绝。
    if proof.leaf_size == 0 || proof.leaf_size > MAX_LEAF_SIZE as u64 || proof.steps.len() > MAX_PROOF_STEPS {
        return Ok(false);
    }
    let is_last_leaf = proof.index + 1 == proof.leaves;
    if leaf.len() as u64 > proof.leaf_size || (!is_last_leaf && leaf.len() as u64 != proof.leaf_size) {
        return Ok(false);
    }
    let mut cur = leaf_hash(leaf);
    for step in &proof.steps {
        let sib = match hex::decode(&step.sibling) {
            Ok(s) if s.len() == 32 => s,
            _ => return Ok(false),
        };
        let mut sib_arr = [0u8; 32];
        sib_arr.copy_from_slice(&sib);
        cur = if step.sibling_is_left { node_hash(&sib_arr, &cur) } else { node_hash(&cur, &sib_arr) };
    }
    Ok(crate::util::ct_eq(&cur, &root))
}

/// 从任意 `Read` 流式计算 Merkle 根（可选包含证明），恒定内存。
pub fn merkle_reader<R: Read>(
    reader: &mut R,
    leaf_size: usize,
    witness: Option<u64>,
    cancel: &CancelToken,
    stage: &'static str,
    total: Option<u64>,
    on_progress: &mut dyn FnMut(crate::stream::Progress),
) -> Result<MerkleDigest> {
    let mut ms = MerkleStream::with_witness(leaf_size, witness);
    let mut buf = vec![0u8; (leaf_size.clamp(MIN_LEAF_SIZE, MAX_LEAF_SIZE)).min(1 << 20).max(1)];
    let mut tk = Tracker::new(stage, total, on_progress);
    loop {
        cancel.check()?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ms.update(&buf[..n]);
        tk.advance(n as u64);
    }
    tk.finish();
    ms.finish()
}

/// 流式 SHA-256（任意大小文件，单遍）
pub fn sha256_reader<R: Read>(
    reader: &mut R,
    cancel: &CancelToken,
    stage: &'static str,
    total: Option<u64>,
    on_progress: &mut dyn FnMut(crate::stream::Progress),
) -> Result<(String, u64)> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut tk = Tracker::new(stage, total, on_progress);
    let mut size = 0u64;
    loop {
        cancel.check()?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        size += n as u64;
        tk.advance(n as u64);
    }
    tk.finish();
    Ok((hex::encode(h.finalize()), size))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest_oneshot(chunks: &[&[u8]], leaf_size: usize, witness: Option<u64>) -> MerkleDigest {
        let mut ms = MerkleStream::with_witness(leaf_size, witness);
        for c in chunks {
            ms.update(c);
        }
        ms.finish().unwrap()
    }

    #[test]
    fn single_leaf_root_is_leaf_hash() {
        let d = digest_oneshot(&[b"hello"], 1024, None);
        assert_eq!(d.root, hex::encode(leaf_hash(b"hello")));
        assert_eq!(d.leaves, 1);
        assert_eq!(d.size, 5);
    }

    #[test]
    fn three_leaves_manual_tree() {
        // leaf_size=4, 数据 10 字节 → 3 个叶子: "abcd", "efgh", "ij"
        let d = digest_oneshot(&[b"abcdefghij"], 4, None);
        let l0 = leaf_hash(b"abcd");
        let l1 = leaf_hash(b"efgh");
        let l2 = leaf_hash(b"ij");
        let n01 = node_hash(&l0, &l1);
        let root = node_hash(&n01, &l2);
        assert_eq!(d.root, hex::encode(root));
        assert_eq!(d.leaves, 3);
        assert_eq!(d.leaf_size, 4);
    }

    #[test]
    fn empty_input_uses_domain_root() {
        let d = digest_oneshot(&[], 1024, None);
        assert_eq!(d.root, hex::encode(empty_root()));
        assert_eq!(d.leaves, 0);
    }

    #[test]
    fn arbitrary_update_splitting_matches_oneshot() {
        let data: Vec<u8> = (0..(100_000u32)).map(|i| (i * 31 % 251) as u8).collect();
        for leaf in [64usize, 1000, 4096, 65536] {
            let a = digest_oneshot(&[&data], leaf, None);
            let mut ms = MerkleStream::new(leaf);
            for piece in data.chunks(777) {
                ms.update(piece);
            }
            let b = ms.finish().unwrap();
            assert_eq!(a, b, "leaf_size={leaf}");
        }
    }

    #[test]
    fn proofs_verify_for_all_indices_and_counts() {
        for n in 1usize..=17 {
            let leaves: Vec<Vec<u8>> = (0..n).map(|i| vec![(i as u8).wrapping_mul(7); 16]).collect();
            let data: Vec<u8> = leaves.concat();
            for idx in 0..n as u64 {
                let mut ms = MerkleStream::with_witness(16, Some(idx));
                for piece in data.chunks(5) {
                    ms.update(piece);
                }
                let d = ms.finish().unwrap();
                let proof = d.proof.clone().expect("witness proof");
                assert_eq!(proof.index, idx);
                assert_eq!(proof.leaves, n as u64);
                assert!(verify_inclusion(&d.root, &leaves[idx as usize], &proof).unwrap(), "n={n} idx={idx}");
                // 篡改叶子必须失败
                let mut bad = leaves[idx as usize].clone();
                bad[0] ^= 0xff;
                assert!(!verify_inclusion(&d.root, &bad, &proof).unwrap());
                // 篡改兄弟哈希必须失败
                if !proof.steps.is_empty() {
                    let mut p2 = proof.clone();
                    p2.steps[0].sibling = "00".repeat(32);
                    assert!(!verify_inclusion(&d.root, &leaves[idx as usize], &p2).unwrap());
                }
            }
        }
    }

    #[test]
    fn witness_index_out_of_range_rejected() {
        let mut ms = MerkleStream::with_witness(16, Some(5));
        ms.update(b"only-one-leaf");
        assert!(ms.finish().is_err());
    }

    #[test]
    fn verify_inclusion_rejects_zero_leaf_size_and_unbounded_steps() {
        let d = digest_oneshot(&[b"abcdefghij"], 4, Some(0));
        let mut proof = d.proof.clone().unwrap();
        // 合法证明仍通过
        assert!(verify_inclusion(&d.root, b"abcd", &proof).unwrap());
        // L-01：leaf_size=0 不允许（即使 root 与路径不变）
        let mut p0 = proof.clone();
        p0.leaf_size = 0;
        assert!(!verify_inclusion(&d.root, b"abcd", &p0).unwrap());
        // leaf_size 超过实现上限
        let mut pbig = proof.clone();
        pbig.leaf_size = MAX_LEAF_SIZE as u64 + 1;
        assert!(!verify_inclusion(&d.root, b"abcd", &pbig).unwrap());
        // steps 超过上限
        proof.steps = (0..=MAX_PROOF_STEPS)
            .map(|_| ProofStep { sibling: "00".repeat(32), sibling_is_left: false })
            .collect();
        assert!(!verify_inclusion(&d.root, b"abcd", &proof).unwrap());
    }

    #[test]
    fn reader_helper_matches_memory() {
        let data: Vec<u8> = (0..50_000u32).map(|i| (i % 256) as u8).collect();
        let mut r = &data[..];
        let cancel = CancelToken::new();
        let d = merkle_reader(&mut r, 4096, Some(3), &cancel, "hash", Some(data.len() as u64), &mut |_| {}).unwrap();
        let e = digest_oneshot(&[&data], 4096, Some(3));
        assert_eq!(d, e);
        assert!(verify_inclusion(&d.root, &data[3 * 4096..4 * 4096], d.proof.as_ref().unwrap()).unwrap());
    }
}
