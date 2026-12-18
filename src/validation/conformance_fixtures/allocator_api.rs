use std::alloc::{AllocError, Allocator, Global, Layout};
use std::cell::Cell;
use std::ptr::NonNull;

struct Counting {
    allocations: Cell<usize>,
    deallocations: Cell<usize>,
    live: Cell<usize>,
    peak: Cell<usize>,
}

unsafe impl Allocator for Counting {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        if layout.size() == 0 {
            return Ok(NonNull::slice_from_raw_parts(NonNull::dangling(), 0));
        }
        let result = Global.allocate(layout);
        if result.is_ok() {
            self.allocations.set(self.allocations.get() + 1);
            let live = self.live.get() + layout.size();
            self.live.set(live);
            self.peak.set(self.peak.get().max(live));
        }
        result
    }

    unsafe fn deallocate(&self, pointer: NonNull<u8>, layout: Layout) {
        if layout.size() == 0 {
            return;
        }
        self.deallocations.set(self.deallocations.get() + 1);
        self.live.set(self.live.get() - layout.size());
        unsafe { Global.deallocate(pointer, layout) }
    }
}

struct Refusing;

unsafe impl Allocator for Refusing {
    fn allocate(&self, _layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        Err(AllocError)
    }

    unsafe fn deallocate(&self, _pointer: NonNull<u8>, _layout: Layout) {}
}

fn main() {
    let counter = Counting {
        allocations: Cell::new(0),
        deallocations: Cell::new(0),
        live: Cell::new(0),
        peak: Cell::new(0),
    };
    let refused = Refusing
        .allocate(Layout::from_size_align(16, 8).expect("The layout is valid"))
        .is_err();
    {
        let mut values = Vec::with_capacity_in(3, &counter);
        values.extend([1u64, 2, 3]);
        let aligned = values.as_ptr() as usize % std::mem::align_of::<u64>() == 0;
        let zero = counter
            .allocate(Layout::from_size_align(0, 8).expect("The layout is valid"))
            .is_ok();
        let mid_ok = counter.live.get() > 0;
        values.push(4);
        let grow_ok = values.as_slice() == [1u64, 2, 3, 4];
        let shrink = {
            let mut shrunk = Vec::with_capacity_in(8, &counter);
            shrunk.extend([10u64, 20, 30, 40]);
            let before = counter.live.get();
            shrunk.shrink_to_fit();
            let after = counter.live.get();
            shrunk.capacity() == shrunk.len()
                && shrunk.as_slice() == [10u64, 20, 30, 40]
                && after < before
        };
        println!(
            "allocator:len={}:aligned={aligned}:zero={zero}:mid_ok={mid_ok}:grow_ok={grow_ok}:shrink_ok={shrink}:refused={refused}",
            values.len()
        );
    }
    let balanced = counter.allocations.get() == counter.deallocations.get();
    let positive = counter.allocations.get() > 0;
    let live_zero = counter.live.get() == 0;
    let peak_positive = counter.peak.get() > 0;
    println!(
        "allocator:balanced={balanced}:positive={positive}:live_zero={live_zero}:peak_positive={peak_positive}"
    );
}
