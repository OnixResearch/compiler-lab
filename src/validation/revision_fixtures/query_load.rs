// Source: rust-lang/rust at 6a58677913ae3e443146503de3933abef0b2eda3.
// Path: tests/incremental/change_private_fn/struct_point.rs.
#![feature(rustc_attrs)]
#![allow(dead_code, internal_features)]
#![crate_type = "rlib"]

#![rustc_partition_codegened(module = "struct_point-point", cfg = "bpass2")]
#![rustc_partition_reused(module = "struct_point-fn_calls_methods_in_same_impl", cfg = "bpass2")]
#![rustc_partition_reused(module = "struct_point-fn_calls_methods_in_another_impl", cfg = "bpass2")]
#![rustc_partition_reused(module = "struct_point-fn_make_struct", cfg = "bpass2")]
#![rustc_partition_reused(module = "struct_point-fn_read_field", cfg = "bpass2")]
#![rustc_partition_reused(module = "struct_point-fn_write_field", cfg = "bpass2")]

pub mod point {
    pub struct Point {
        pub x: f32,
        pub y: f32,
    }

    fn distance_squared(this: &Point) -> f32 {
        #[cfg(bpass1)]
        return this.x + this.y;
        #[cfg(bpass2)]
        return this.x * this.x + this.y * this.y;
    }

    impl Point {
        pub fn distance_from_origin(&self) -> f32 {
            distance_squared(self).sqrt()
        }
    }

    impl Point {
        pub fn translate(&mut self, x: f32, y: f32) {
            self.x += x;
            self.y += y;
        }
    }
}

pub mod fn_calls_methods_in_same_impl {
    use super::point::Point;

    #[rustc_clean(cfg = "bpass2", loaded_from_disk = "typeck_root")]
    pub fn check() {
        let x = Point { x: 2.0, y: 2.0 };
        x.distance_from_origin();
    }
}

pub mod fn_calls_methods_in_another_impl {
    use super::point::Point;

    #[rustc_clean(cfg = "bpass2")]
    pub fn check() {
        let mut x = Point { x: 2.0, y: 2.0 };
        x.translate(3.0, 3.0);
    }
}

pub mod fn_make_struct {
    use super::point::Point;

    #[rustc_clean(cfg = "bpass2")]
    pub fn make_origin() -> Point {
        Point { x: 2.0, y: 2.0 }
    }
}

pub mod fn_read_field {
    use super::point::Point;

    #[rustc_clean(cfg = "bpass2")]
    pub fn get_x(p: Point) -> f32 {
        p.x
    }
}

pub mod fn_write_field {
    use super::point::Point;

    #[rustc_clean(cfg = "bpass2")]
    pub fn inc_x(p: &mut Point) {
        p.x += 1.0;
    }
}
