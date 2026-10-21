macro_rules! choose {
    ($value:expr) => {
        if $value & 1 == 0 {
            $value.wrapping_add(11)
        } else {
            $value.wrapping_mul(3)
        }
    };
}

#[inline(never)]
fn generic<T: Into<u64>>(value: T, enabled: bool) -> u64 {
    let value = value.into();
    if enabled && value > 2 {
        value - 2
    } else {
        value + 5
    }
}

#[inline(never)]
pub fn exercise(input: u8) -> u64 {
    let mut value = if input == 0 {
        generic(0_u8, false)
    } else if input < 4 {
        generic(input, true)
    } else {
        generic(u16::from(input), input != 7)
    };
    value = choose!(value);
    for index in 0..input {
        if index == 3 {
            continue;
        }
        value = value.wrapping_add(u64::from(index));
        if value > 80 {
            break;
        }
    }
    while value > 40 {
        value -= 7;
    }
    std::hint::black_box(value)
}
