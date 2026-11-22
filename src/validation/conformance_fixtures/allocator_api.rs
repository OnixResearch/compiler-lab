use std::alloc::{AllocError, Allocator, Global, Layout};
use std::cell::Cell;
use std::ptr::NonNull;

struct Counting {
    allocations: Cell<usize>,
    deallocations: Cell<usize>,
}

unsafe impl Allocator for Counting {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        if layout.size() == 0 {
            return Ok(NonNull::slice_from_raw_parts(NonNull::dangling(), 0));
        }
        let result = Global.allocate(layout);
        if result.is_ok() {
            self.allocations.set(self.allocations.get() + 1);
        }
        result
    }

    unsafe fn deallocate(&self, pointer: NonNull<u8>, layout: Layout) {
        if layout.size() == 0 {
            return;
        }
        self.deallocations.set(self.deallocations.get() + 1);
        unsafe { Global.deallocate(pointer, layout) }
    }
}

fn main() {
    let counter = Counting {
        allocations: Cell::new(0),
        deallocations: Cell::new(0),
    };
    {
        let mut values = Vec::with_capacity_in(3, &counter);
        values.extend([1u64, 2, 3]);
        let aligned = values.as_ptr() as usize % std::mem::align_of::<u64>() == 0;
        let zero = counter.allocate(Layout::from_size_align(0, 8).expect("The layout is valid")).is_ok();
        let mid_ok = counter.deallocations.get() <= counter.allocations.get();
        println!("allocator:len={}:aligned={aligned}:zero={zero}:mid_ok={mid_ok}", values.len());
    }
    let balanced = counter.allocations.get() == counter.deallocations.get();
    let positive = counter.allocations.get() > 0;
    println!("allocator:balanced={balanced}:positive={positive}");
}
