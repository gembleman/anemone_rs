use super::*;

#[test]
fn client_point_packs_into_the_low_and_high_words() {
    assert_eq!(pack_point(POINT { x: 0, y: 0 }), 0);
    assert_eq!(pack_point(POINT { x: 3, y: 7 }), 0x0007_0003);
}

#[test]
fn negative_client_coordinates_keep_their_sign_in_16_bits() {
    let packed = pack_point(POINT { x: -5, y: -1 }) as u32;
    assert_eq!(packed & 0xffff, 0xfffb);
    assert_eq!((packed >> 16) & 0xffff, 0xffff);
}
