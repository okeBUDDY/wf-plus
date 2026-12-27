//! Checks the f32 model of the original's maths against the x87 itself
//! (x86_64 only): the FPU set up as Direct3D 7 left it, precision control
//! 24 bits (FLDCW 0x007f), round to nearest, then FSIN / FPATAN / FSQRT
//! as the CRT's _CIsin, _CIatan2 and _CIsqrt use them.

use super::math;
use std::arch::asm;

/// x87 control word: all exceptions masked, PC = 24 bits, RC = nearest.
const CW_PC24: u16 = 0x007f;

fn fsin(x: f32) -> f32 {
    let mut out = 0f32;
    // SAFETY: only the x87 stack and the given memory are touched; FNINIT
    // leaves the stack empty and FSTP pops what FLD pushed.
    unsafe {
        asm!(
            "fninit",
            "fldcw word ptr [{cw}]",
            "fld dword ptr [{x}]",
            "fsin",
            "fstp dword ptr [{o}]",
            cw = in(reg) &CW_PC24,
            x = in(reg) &x,
            o = in(reg) &mut out,
            out("st(0)") _, out("st(1)") _,
        );
    }
    out
}

fn fcos(x: f32) -> f32 {
    let mut out = 0f32;
    // SAFETY: as in fsin.
    unsafe {
        asm!(
            "fninit",
            "fldcw word ptr [{cw}]",
            "fld dword ptr [{x}]",
            "fcos",
            "fstp dword ptr [{o}]",
            cw = in(reg) &CW_PC24,
            x = in(reg) &x,
            o = in(reg) &mut out,
            out("st(0)") _,
        );
    }
    out
}

fn fpatan(y: f32, x: f32) -> f32 {
    let mut out = 0f32;
    // SAFETY: as in fsin; FPATAN pops one of the two values pushed.
    unsafe {
        asm!(
            "fninit",
            "fldcw word ptr [{cw}]",
            "fld dword ptr [{y}]",
            "fld dword ptr [{x}]",
            "fpatan",
            "fstp dword ptr [{o}]",
            cw = in(reg) &CW_PC24,
            y = in(reg) &y,
            x = in(reg) &x,
            o = in(reg) &mut out,
            out("st(0)") _, out("st(1)") _,
        );
    }
    out
}

/// FPATAN, FMUL: the angle stays at full precision on the stack.
fn fpatan_mul(y: f32, x: f32, k: f32) -> f32 {
    let mut out = 0f32;
    // SAFETY: as in fpatan.
    unsafe {
        asm!(
            "fninit",
            "fldcw word ptr [{cw}]",
            "fld dword ptr [{y}]",
            "fld dword ptr [{x}]",
            "fpatan",
            "fmul dword ptr [{k}]",
            "fstp dword ptr [{o}]",
            cw = in(reg) &CW_PC24,
            y = in(reg) &y,
            x = in(reg) &x,
            k = in(reg) &k,
            o = in(reg) &mut out,
            out("st(0)") _, out("st(1)") _,
        );
    }
    out
}

/// FSIN, FCOS and FMUL of LaserSprite::Move: (sin(a) * k, cos(a) * k).
fn fsincos_mul(a: f32, k: f32) -> [f32; 2] {
    let (mut s, mut c) = (0f32, 0f32);
    // SAFETY: as in fsin.
    unsafe {
        asm!(
            "fninit",
            "fldcw word ptr [{cw}]",
            "fld dword ptr [{a}]",
            "fsin",
            "fmul dword ptr [{k}]",
            "fstp dword ptr [{s}]",
            "fld dword ptr [{a}]",
            "fcos",
            "fmul dword ptr [{k}]",
            "fstp dword ptr [{c}]",
            cw = in(reg) &CW_PC24,
            a = in(reg) &a,
            k = in(reg) &k,
            s = in(reg) &mut s,
            c = in(reg) &mut c,
            out("st(0)") _, out("st(1)") _,
        );
    }
    [s, c]
}

/// `0x100 - (int)(atan2(dy, dx) * -162.97466f)` on the x87: the product
/// rounded to 24 bits, then truncated.
fn x87_angle_of(dx: f32, dy: f32) -> u16 {
    let p = fpatan_mul(dy, dx, -162.974_66);
    0x100i32.wrapping_sub(math::ftol(p)) as u16
}

fn fsqrt(x: f32) -> f32 {
    let mut out = 0f32;
    // SAFETY: as in fsin.
    unsafe {
        asm!(
            "fninit",
            "fldcw word ptr [{cw}]",
            "fld dword ptr [{x}]",
            "fsqrt",
            "fstp dword ptr [{o}]",
            cw = in(reg) &CW_PC24,
            x = in(reg) &x,
            o = in(reg) &mut out,
            out("st(0)") _,
        );
    }
    out
}

#[test]
fn sin_table_matches_the_x87() {
    #[allow(clippy::approx_constant)]
    let step = 2.0f32 * 3.141_592_65_f32 / 1024.0f32;
    let table = math::sin_table();
    let mut bad = Vec::new();
    for (i, &v) in table.iter().enumerate() {
        let x = fsin(i as f32 * step);
        if x.to_bits() != v.to_bits() {
            bad.push((i, v, x));
        }
    }
    assert!(bad.is_empty(), "{} of 0x500 entries differ: {:?}", bad.len(), &bad[..bad.len().min(8)]);
}

#[test]
fn angle_of_matches_the_x87() {
    let mut bad = Vec::new();
    // Screen-sized differences, whole and quarter pixels.
    for dy in (-480 * 4..=480 * 4).step_by(3) {
        for dx in (-640 * 4..=640 * 4).step_by(7) {
            let (fx, fy) = (dx as f32 * 0.25, dy as f32 * 0.25);
            if math::angle_of(fx, fy) != x87_angle_of(fx, fy) {
                bad.push((fx, fy));
            }
        }
    }
    assert!(bad.is_empty(), "{} inputs differ: {:?}", bad.len(), &bad[..bad.len().min(8)]);
}

/// Positions between pixels, where rounding the angle before the product
/// shows (about 1 in 150,000), and the beam's tip at any angle.
#[test]
fn angle_and_beam_products_round_once() {
    let mut rng = 1u32;
    let mut next = |range: f32| {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (rng >> 8) as f32 / 16_777_216.0 * range - range * 0.5
    };
    let (mut angles, mut tips) = (0, 0);
    for _ in 0..3_000_000 {
        let (dx, dy, a) = (next(1280.0), next(960.0), next(6.25));
        angles += (math::angle_of(dx, dy) != x87_angle_of(dx, dy)) as u32;
        tips += (super::actor::player::laser_tip(a).map(f32::to_bits) != fsincos_mul(a, 140.0).map(f32::to_bits)) as u32;
    }
    assert_eq!((angles, tips), (0, 0));
}

#[test]
fn sqrt_matches_the_x87() {
    for i in 0..200_000u32 {
        let x = i as f32 * 0.37 + (i % 7) as f32 * 0.001;
        assert_eq!(((x as f64).sqrt() as f32).to_bits(), fsqrt(x).to_bits(), "sqrt({x})");
    }
}

#[test]
#[ignore]
fn print_sin_table_bits() {
    #[allow(clippy::approx_constant)]
    let step = 2.0f32 * 3.141_592_65_f32 / 1024.0f32;
    let bits: Vec<String> = (0..0x500).map(|i| format!("0x{:08x}", fsin(i as f32 * step).to_bits())).collect();
    println!("BITS {}", bits.join(","));
}

/// LaserSprite::Move's angle and tip: atan2(dx, -dy), then sin and cos of
/// it, as libm (the sim) and the x87 compute them.
#[test]
fn laser_trig_matches_the_x87() {
    let mut bad = Vec::new();
    for dy in (-480 * 2..=480 * 2).step_by(5) {
        for dx in (-640 * 2..=640 * 2).step_by(3) {
            let (fx, fy) = (dx as f32 * 0.5 + 0.125, dy as f32 * 0.5 - 0.0625);
            let a = libm::atan2(fx as f64, -fy as f64) as f32;
            let x = fpatan(fx, -fy);
            if a.to_bits() != x.to_bits() {
                bad.push(("atan2", fx, fy));
                continue;
            }
            if (libm::sin(a as f64) as f32).to_bits() != fsin(a).to_bits() {
                bad.push(("sin", fx, fy));
            }
            if (libm::cos(a as f64) as f32).to_bits() != fcos(a).to_bits() {
                bad.push(("cos", fx, fy));
            }
        }
    }
    assert!(bad.is_empty(), "{} inputs differ: {:?}", bad.len(), &bad[..bad.len().min(8)]);
}

/// libm against FSIN/FCOS over every f32 in [-pi, pi] at a stride, and
/// FPATAN over a grid of quadrants and magnitudes.
#[test]
fn libm_sweeps_match_the_x87() {
    let mut bad = Vec::new();
    let pi = std::f32::consts::PI;
    let (lo, hi) = ((-pi).to_bits(), pi.to_bits());
    // Negative floats: bits from -0 up to -pi; positive: 0 up to pi.
    for bits in (0..=hi).step_by(97).chain((0x8000_0000..=lo).step_by(97)) {
        let x = f32::from_bits(bits);
        if (libm::sin(x as f64) as f32).to_bits() != fsin(x).to_bits() {
            bad.push(("sin", x, 0.0));
        }
        if (libm::cos(x as f64) as f32).to_bits() != fcos(x).to_bits() {
            bad.push(("cos", x, 0.0));
        }
    }
    for i in -300..=300 {
        for j in -300..=300 {
            let (y, x) = (i as f32 * 1.37, j as f32 * 2.11);
            if (libm::atan2(y as f64, x as f64) as f32).to_bits() != fpatan(y, x).to_bits() {
                bad.push(("atan2", y, x));
            }
        }
    }
    assert!(bad.is_empty(), "{} inputs differ: {:?}", bad.len(), &bad[..bad.len().min(8)]);
}
