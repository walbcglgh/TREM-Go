//! 多邊形三角化 —— ear clipping，支援帶洞的環。
//!
//! epaint 的 [`egui::epaint::PathShape`] 填色只做 fan triangulation（見
//! `epaint::tessellator::triangulate_convex_path`），只適用凸多邊形。
//! 縣市與鄉鎮的行政區邊界是非凸的，甚至帶洞（`tw_county.json` 裡有 2 個），
//! 直接用 `PathShape` 填色會畫出破圖，所以這裡自己三角化，
//! 產出的索引交給 [`egui::Mesh`] 畫。
//!
//! 演算法是標準的 ear clipping：先把每個洞用一條「橋」縫進外環，
//! 讓整個形狀變成一個簡單多邊形，再反覆剪掉耳朵。
//!
//! [`egui::Mesh`]: egui::Mesh
//! [`egui::epaint::PathShape`]: egui::epaint::PathShape

use egui::Vec2;

/// 三角化的結果。
///
/// `triangles` 的索引指向 `vertices`；橋接洞時會產生重複頂點，
/// 所以 `vertices` 的長度可能比原始環的總點數多。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Triangulation {
    /// 平面座標的頂點。
    pub vertices: Vec<Vec2>,
    /// 三角形索引。
    pub triangles: Vec<[u32; 3]>,
}

/// 三角化一個帶洞的多邊形。
///
/// `outer` 是外環，`holes` 是零或多個洞。環的方向不拘 —— 內部會統一成
/// 外環逆時針、洞順時針。重複的相鄰點會先去掉。
pub fn triangulate(outer: &[Vec2], holes: &[Vec<Vec2>]) -> Triangulation {
    let mut vertices: Vec<Vec2> = Vec::new();
    let mut polygon: Vec<u32> = Vec::new();

    push_ring(outer, &mut vertices, &mut polygon);
    // 外環統一成逆時針（signed area > 0），之後耳判定才一致。
    if signed_area(&polygon, &vertices) < 0.0 {
        polygon.reverse();
    }

    // 洞由最左邊的開始縫 —— 這個順序讓後面的洞不會被先縫的橋擋住。
    let mut ordered: Vec<(f32, &Vec<Vec2>)> = holes
        .iter()
        .filter(|hole| hole.len() >= 3)
        .map(|hole| {
            let left = hole.iter().fold(f32::INFINITY, |m, p| m.min(p.x));
            (left, hole)
        })
        .collect();
    ordered.sort_by(|a, b| b.0.total_cmp(&a.0));

    for (_, hole) in ordered {
        let mut ring: Vec<u32> = Vec::new();
        push_ring(hole, &mut vertices, &mut ring);
        if ring.len() < 3 {
            continue;
        }
        if signed_area(&ring, &vertices) > 0.0 {
            ring.reverse();
        }
        // 洞的最左點 —— 橋接從這裡出發。
        let hole_left = ring
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                vertices[**a as usize]
                    .x
                    .total_cmp(&vertices[**b as usize].x)
            })
            .map(|(i, _)| i)
            .unwrap_or(0);

        if let Some(bridge) = find_bridge(&polygon, hole_left, &ring, &vertices) {
            splice_hole(&mut polygon, &ring, hole_left, bridge);
        }
    }

    let mut triangles = Vec::new();
    ear_clip(&mut polygon, &vertices, &mut triangles);
    Triangulation {
        vertices,
        triangles,
    }
}

/// 把環的點放進 `vertices`，索引放進 `out`，並清掉三種退化的點：
///
/// - 相鄰重複點（`a → a`）
/// - 首尾重複點（GeoJSON 的環會用同一個點收尾）
/// - 往返線段（`a → b → a`）
///
/// 往返線段是舊版地圖資料的瑕疵 —— `tw_county.json` 裡有 67 個環這樣，
/// 連江縣一個島甚至有 `a → b → a → b` 的鋸齒。留著它們會讓 ear clipping
/// 剪出重疊的三角形（面積比實際多 15%）。
fn push_ring(ring: &[Vec2], vertices: &mut Vec<Vec2>, out: &mut Vec<u32>) {
    for point in ring {
        if out
            .last()
            .is_some_and(|&last| vertices[last as usize] == *point)
        {
            continue;
        }
        out.push(vertices.len() as u32);
        vertices.push(*point);
    }

    // 首尾重複點：`out` 的索引是照 `vertices` 的尾端依序推入的，
    // 所以兩邊一起 pop 才不會留下沒有任何三角形引用的孤兒頂點。
    while out.len() > 1 {
        let first = vertices[out[0] as usize];
        let last = vertices[out[out.len() - 1] as usize];
        if first != last {
            break;
        }
        out.pop();
        vertices.pop();
    }

    // 往返線段 `a → b → a`：去掉 b 與重複的 a。鋸齒（`a → b → a → b`）
    // 會在下一輪被收斂成 `a → b`。
    loop {
        let n = out.len();
        if n < 3 {
            break;
        }
        let mut removed = false;
        for i in 0..n {
            let a = vertices[out[i] as usize];
            let b = vertices[out[(i + 1) % n] as usize];
            let c = vertices[out[(i + 2) % n] as usize];
            if a == c && a != b {
                // 兩個位置都要移除。環狀索引下 `(i+1) % n` 可能等於 `n-1`，
                // 移除後長度變成 `n-1`，第二次 remove 同一個索引就會越界。
                // 所以先算出兩個索引，由大到小移除。
                let first = (i + 1) % n;
                let second = (i + 2) % n;
                let (hi, lo) = if first > second {
                    (first, second)
                } else {
                    (second, first)
                };
                out.remove(hi);
                out.remove(lo);
                removed = true;
                break;
            }
        }
        if !removed {
            break;
        }
    }
}

/// 有號面積（正 = 逆時針）。
///
/// 用 `f64` 計算 —— 這裡和 [`cross`] 一樣會發生災難性抵銷：座標在 110 上下，
/// `a.x * b.y - b.x * a.y` 是兩個上萬的數相減，結果可能只有 1e-4。
/// 連江縣一個 13 點的島用 `f32` 累加出來的 signed area 是**恰好 0.0**
/// （真值是 -9.5e-5），於是 `signed_area < 0.0` 為假、不 reverse，
/// 環保持順時針，`is_ear` 一個耳朵都找不到，只能連續硬剪 —— 面積多算 38%。
fn signed_area(ring: &[u32], vertices: &[Vec2]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    for (i, &current) in ring.iter().enumerate() {
        let a = vertices[current as usize];
        let b = vertices[ring[(i + 1) % n] as usize];
        sum += f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y);
    }
    sum * 0.5
}

/// 叉積 —— 正值代表 `a → b → c` 是逆時針轉向。
///
/// 用 `f64` 計算。平面座標在 110 上下、多邊形的邊長只有 1e-3 量級，
/// `f32` 的叉積在這裡相對誤差很大，而 `is_ear` 是靠它的正負判定凸凹的。
/// 這不是 38% 面積誤差的元凶（那是 [`signed_area`]），但同樣是精度地雷。
fn cross(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    let (abx, aby) = (
        f64::from(b.x) - f64::from(a.x),
        f64::from(b.y) - f64::from(a.y),
    );
    let (acx, acy) = (
        f64::from(c.x) - f64::from(a.x),
        f64::from(c.y) - f64::from(a.y),
    );
    abx * acy - aby * acx
}

/// 點是否在三角形內（含邊界）。
///
/// 邊界算在內 —— 與 earcut 的 `pointInTriangle` 一致：落在耳朵邊上的頂點
/// 會擋住這個耳朵，逼演算法先處理退化情況。
fn point_in_triangle(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let d1 = cross(a, b, p);
    let d2 = cross(b, c, p);
    let d3 = cross(c, a, p);
    let has_negative = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let has_positive = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(has_negative && has_positive)
}

/// 找一個外環上的點當橋接點。
///
/// 第一步：從洞的最左點往左射線，取第一個碰到的邊上 x 較大的端點當候選。
/// 第二步：如果三角形（洞的最左點、射線交點、候選點）裡還有其他外環頂點，
/// 改挑其中「角度最小」的那個 —— 否則橋可能會穿過別的邊。
///
/// `hole_left` 是洞環上最左點的位置。
fn find_bridge(
    polygon: &[u32],
    hole_left: usize,
    hole: &[u32],
    vertices: &[Vec2],
) -> Option<usize> {
    let h = vertices[hole[hole_left] as usize];

    let n = polygon.len();
    let mut best_x = f32::NEG_INFINITY;
    let mut candidate: Option<usize> = None;

    for (i, &current) in polygon.iter().enumerate() {
        let p = vertices[current as usize];
        let q = vertices[polygon[(i + 1) % n] as usize];
        // 邊必須跨越 h 的 y，且不是水平邊。
        if (p.y > h.y) == (q.y > h.y) {
            continue;
        }
        let x = p.x + (h.y - p.y) * (q.x - p.x) / (q.y - p.y);
        if x <= h.x && x > best_x {
            best_x = x;
            candidate = Some(if p.x < q.x { i } else { (i + 1) % n });
        }
    }

    let candidate = candidate?;
    if best_x == h.x {
        // 洞剛好碰到外環邊 —— 直接用這個端點。
        return Some(candidate);
    }

    // 第二步：在三角形裡找更好的橋接點。
    let m = vertices[polygon[candidate] as usize];
    let corner = Vec2::new(best_x, h.y);
    let (a, b) = if h.y < m.y { (h, corner) } else { (corner, h) };

    let mut best = candidate;
    let mut tan_min = f32::INFINITY;
    for (i, &current) in polygon.iter().enumerate() {
        let p = vertices[current as usize];
        // 只看落在候選點與洞的最左點之間的外環頂點（m.x > h.x 時這個範圍是空的）。
        if !(m.x..=h.x).contains(&p.x) || p.x == h.x {
            continue;
        }
        if !point_in_triangle(p, a, b, m) {
            continue;
        }
        // 落在洞裡面的外環頂點不能當橋接點 —— 橋會穿過洞。
        if point_in_ring(p, hole, vertices) {
            continue;
        }
        let tan = (h.y - p.y).abs() / (h.x - p.x);
        if tan < tan_min {
            best = i;
            tan_min = tan;
        }
    }
    Some(best)
}

/// 點是否在環內（射線法）。
fn point_in_ring(p: Vec2, ring: &[u32], vertices: &[Vec2]) -> bool {
    let n = ring.len();
    let mut inside = false;
    for (i, &current) in ring.iter().enumerate() {
        let a = vertices[current as usize];
        let b = vertices[ring[(i + 1) % n] as usize];
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
            if x > p.x {
                inside = !inside;
            }
        }
    }
    inside
}

/// 把洞縫進外環：`bridge` 是外環上的索引位置。
///
/// 結果是 `polygon[..=bridge] + hole（從最左點繞一圈）+ hole 最左點 + bridge + polygon[bridge+1..]`。
fn splice_hole(polygon: &mut Vec<u32>, hole: &[u32], hole_left: usize, bridge: usize) {
    let bridge_vertex = polygon[bridge];
    let mut merged = Vec::with_capacity(polygon.len() + hole.len() + 2);
    merged.extend_from_slice(&polygon[..=bridge]);
    for k in 0..hole.len() {
        merged.push(hole[(hole_left + k) % hole.len()]);
    }
    merged.push(hole[hole_left]);
    merged.push(bridge_vertex);
    merged.extend_from_slice(&polygon[bridge + 1..]);
    *polygon = merged;
}

/// 耳朵剪裁。
///
/// 每一輪要嘛剪掉一個耳朵、要嘛把游標往前移；連續 `n` 次都找不到耳朵就硬剪一個，
/// 所以頂點數保證一路遞減 —— 不需要額外的迭代上限。
fn ear_clip(polygon: &mut Vec<u32>, vertices: &[Vec2], out: &mut Vec<[u32; 3]>) {
    let mut cursor = 0usize;
    // 連續找不到耳朵的次數。
    let mut misses = 0usize;

    while polygon.len() > 3 {
        let n = polygon.len();
        let i = cursor % n;
        let prev = polygon[(i + n - 1) % n];
        let current = polygon[i];
        let next = polygon[(i + 1) % n];

        if is_ear(prev, current, next, polygon, vertices) {
            out.push([prev, current, next]);
            polygon.remove(i);
            misses = 0;
        } else {
            cursor = (i + 1) % n;
            misses += 1;
            if misses > n {
                // 沒有任何耳朵 —— 形狀可能自交或退化，剪掉目前這個點止血。
                out.push([prev, current, next]);
                polygon.remove(i);
                misses = 0;
            }
        }
    }

    if polygon.len() == 3 {
        out.push([polygon[0], polygon[1], polygon[2]]);
    }
}

/// `(prev, current, next)` 是不是耳朵 —— 凸，且三角形內沒有其他頂點。
fn is_ear(prev: u32, current: u32, next: u32, polygon: &[u32], vertices: &[Vec2]) -> bool {
    let a = vertices[prev as usize];
    let b = vertices[current as usize];
    let c = vertices[next as usize];
    if cross(a, b, c) <= 0.0 {
        return false;
    }
    for &index in polygon {
        if index == prev || index == current || index == next {
            continue;
        }
        let p = vertices[index as usize];
        // 橋接產生的重複頂點不算數。
        if p == a || p == b || p == c {
            continue;
        }
        if point_in_triangle(p, a, b, c) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 三角形面積總和。
    fn area(t: &Triangulation) -> f64 {
        t.triangles
            .iter()
            .map(|&[a, b, c]| {
                cross(
                    t.vertices[a as usize],
                    t.vertices[b as usize],
                    t.vertices[c as usize],
                )
                .abs()
                    * 0.5
            })
            .sum()
    }

    fn square(x: f32, y: f32, size: f32) -> Vec<Vec2> {
        vec![
            Vec2::new(x, y),
            Vec2::new(x + size, y),
            Vec2::new(x + size, y + size),
            Vec2::new(x, y + size),
        ]
    }

    #[test]
    fn triangulates_a_square() {
        let t = triangulate(&square(0.0, 0.0, 10.0), &[]);
        assert_eq!(t.triangles.len(), 2);
        assert!(
            (area(&t) - 100.0).abs() < 1e-3,
            "面積應為 100，實得 {}",
            area(&t)
        );
    }

    #[test]
    fn handles_either_winding() {
        let mut ring = square(0.0, 0.0, 10.0);
        ring.reverse();
        let t = triangulate(&ring, &[]);
        assert!((area(&t) - 100.0).abs() < 1e-3);
    }

    #[test]
    fn triangulates_a_concave_l_shape() {
        // L 形：面積 3 個 10x10 單位方格 = 300。
        let l = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 20.0),
            Vec2::new(0.0, 20.0),
        ];
        let t = triangulate(&l, &[]);
        assert_eq!(t.triangles.len(), 4, "6 個頂點的簡單多邊形應有 4 個三角形");
        assert!(
            (area(&t) - 300.0).abs() < 1e-3,
            "面積應為 300，實得 {}",
            area(&t)
        );
    }

    #[test]
    fn triangulates_a_square_with_a_hole() {
        // 外 10x10，洞 4x4 置中 → 面積 100 - 16 = 84。
        let hole = square(3.0, 3.0, 4.0);
        let t = triangulate(&square(0.0, 0.0, 10.0), &[hole]);
        assert!(
            (area(&t) - 84.0).abs() < 1e-2,
            "面積應為 84，實得 {}",
            area(&t)
        );
    }

    #[test]
    fn drops_the_duplicated_closing_point() {
        let mut ring = square(0.0, 0.0, 10.0);
        ring.push(ring[0]);
        let t = triangulate(&ring, &[]);
        assert_eq!(t.vertices.len(), 4, "首尾重複點應被去掉");
        assert!((area(&t) - 100.0).abs() < 1e-3);
    }

    #[test]
    fn degenerate_rings_do_not_panic() {
        assert!(triangulate(&[], &[]).triangles.is_empty());
        assert!(triangulate(&[Vec2::ZERO, Vec2::ZERO], &[])
            .triangles
            .is_empty());
        let collinear = [Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)];
        // 共線的三個點面積為 0，不該 panic。
        assert!(area(&triangulate(&collinear, &[])).abs() < 1e-3);
    }
}
