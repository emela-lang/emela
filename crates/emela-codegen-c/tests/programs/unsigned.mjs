// The host side of `unsigned_external.emel` on JS. A UInt8 or a UInt is a number, and a UInt64 is
// a bigint, from 0 to the largest value of the type.
export const half8 = (n) => n >>> 1;
export const half32 = (n) => Math.floor(n / 2);
export const half64 = (n) => n / 2n;
export const odd8 = (n) => n * 2 + 1;
export const odd32 = (n) => n * 2 + 1;
export const odd64 = (n) => n * 2n + 1n;
export const later8 = async (n) => n;
export const later32 = async (n) => n;
export const later64 = async (n) => n;
