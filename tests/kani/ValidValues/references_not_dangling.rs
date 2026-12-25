// Copyright Kani Contributors
// SPDX-License-Identifier: Apache-2.0 OR MIT
// kani-flags: -Z valid-value-checks

//! References to live memory, including zero-sized pointees, unsized pointees and trait objects,
//! pass the check that references are not dangling.

trait Get {
    fn get(&self) -> u32;
}

struct S {
    a: u32,
    b: [u8; 3],
}

impl Get for S {
    fn get(&self) -> u32 {
        self.a
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn references_to_live_memory() {
    let s = S { a: 1, b: [1, 2, 3] };
    let d: &dyn Get = &s;
    assert!(d.get() == 1);
    let v = vec![1u8, 2, 3];
    let mut sum = 0u32;
    for x in v.iter() {
        sum += *x as u32;
    }
    assert!(sum == 6);
    let st: &str = "abc";
    assert!(st.len() == 3);
    let tail: &[u8] = &s.b[1..];
    assert!(tail.len() == 2);
    let empty: &[u8] = &s.b[3..];
    assert!(empty.is_empty());
    let b = Box::new(S { a: 5, b: [0; 3] });
    let rb: &S = &b;
    assert!(rb.a == 5);
    let unit: &() = &();
    std::hint::black_box(unit);
    let p = &s as *const S;
    let r = unsafe { &*p };
    assert!(r.b[2] == 3);
}

/// A dangling reference to a zero-sized type is not undefined behavior.
#[kani::proof]
fn dangling_zero_sized() {
    let r: &() = unsafe { &*std::ptr::NonNull::<()>::dangling().as_ptr() };
    std::hint::black_box(r);
}
