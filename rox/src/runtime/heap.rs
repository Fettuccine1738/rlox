#![allow(unused)]
use core::panic;
use std::array;
use std::collections::HashMap;
use std::fmt::Display;
use std::hash::Hash;
use std::ops::Bound;
use std::ptr::null_mut;
use std::rc::Rc;

use crate::core::value::ObjId;
use crate::core::value::Value;
use crate::data_structures::map::HashTable;
use crate::runtime::gc::GcMode;
use crate::runtime::gc::Trace;
use crate::runtime::lang::CallFrame;
use crate::runtime::lang::Function;
use crate::runtime::vm::VM;

use rlox_gc_derive::Trace;
use string_interner::symbol::SymbolU32;

/// Next threshold that triggers gc collection
const GC_THRESHOLD: usize = 1024 * 1024; // 1 MB

#[derive(Debug, Clone, Trace)]
pub(crate) struct GcObject {
    pub value: GcValue,
    #[unsafe_ignore_trace]
    is_marked: bool,
}

impl GcObject {
    pub(crate) fn new(gcvalue: GcValue) -> Self {
        Self {
            value: gcvalue,
            is_marked: false,
        }
    }

    pub(crate) fn as_function(&self) -> Option<Rc<Function>> {
        if let GcValue::Closure(lc) = &self.value {
            return Some(lc.function.clone());
        }
        None
    }

    // WARNING: always clone the GcOBject before use, because we consume
    // its value
    pub(crate) fn as_class(self) -> Option<LoxClass> {
        if let GcValue::Class(lc) = self.value {
            return Some(lc);
        }
        None
    }

    /// returns a boolean if the set operation was succesful i.e
    /// field is a list and the array index is valid.
    pub(crate) fn set_list_item(&mut self, at: usize, with: Value) -> bool {
        if let GcValue::List(list) = &mut self.value {
            if list.0.len() > at {
                list.0[at] = with;
                return true;
            }
            return false;
        }
        false
    }

    pub(crate) fn get_list_item(&self, at: usize) -> Option<Value> {
        if let GcValue::List(list) = &self.value {
            return list.0.get(at).cloned();
        }
        None
    }

    pub(crate) fn is_instance(&self) -> bool {
        matches!(self.value, GcValue::Instance(_))
    }

    pub(crate) fn is_closure(&self) -> bool {
        matches!(self.value, GcValue::Closure(_))
    }

    pub(crate) fn is_class(&self) -> bool {
        matches!(self.value, GcValue::Class(_))
    }

    pub(crate) fn is_method(&self) -> bool {
        matches!(self.value, GcValue::Method(_))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LoxVec(pub Vec<Value>);

impl Trace for LoxVec {
    fn trace(&self, heap: &mut super::heap::Heap) {
        for v in self.0.iter() {
            if let Value::Object(id) = v {
                id.trace(heap);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Trace)]
pub(crate) struct BoundMethod {
    pub receiver: ObjId, // points to the LoxInstance
    pub closure: ObjId,  //  points to the LoxClosure on the heap
}

impl BoundMethod {
    pub fn new(receiver: ObjId, closure: ObjId) -> Self {
        Self { receiver, closure }
    }
}

/// Classes : are how we create new instances, name required to get instance
/// contain methods: behavior of Instances
#[derive(Debug, Clone)]
pub(crate) struct LoxClass {
    name: String,       // we can use LoxString here but this is easier for debugging
    methods: HashTable, // HashMap<SymbolU32, Function>
}

impl Trace for LoxClass {
    fn trace(&self, heap: &mut super::heap::Heap) {
        heap.mark_table(&self.methods);
    }
}

impl LoxClass {
    pub fn new(name: String) -> Self {
        Self {
            name,
            methods: HashTable::new(),
        }
    }

    pub fn add_method(&mut self, name: SymbolU32, method: ObjId) {
        let _ = self.methods.insert(name, Value::Object(method));
    }

    pub fn get_method(&self, name: SymbolU32) -> Option<Value> {
        self.methods.get(name)
    }
}

/// From the user’s perspective, an instance of Cake is a different
/// type of object than an instance of Pie. But, from the VM’s
/// perspective, every class the user defines is simply another
/// value of type ObjClass. Likewise, each instance in the user’s
/// program, no matter what class it is an instance of, is an ObjInstance.
#[derive(Debug, Clone)]
pub(crate) struct LoxInstance {
    pub class: ObjId,
    // we iterate through this fields to find the symbol a field's name points at
    // e.g foo(Symbol 1), bar(.. 8) [(1, NUm(20)), (8, String(...))]
    fields: Vec<(SymbolU32, Value)>,
}

impl LoxInstance {
    pub fn new(clazz: ObjId) -> Self {
        // TODO: the fields of an instance are already interned and always
        // return a compact 32 bit symbol. can we use this symbol to index a vec!
        // instead of an hashtable?
        // LIMITATIONS:
        // Hashtable may rehash so there may be a small cost to pay on misses.
        // The symbol are not aligned for access. i.e
        // interner{`Foo`(sybmol = 1),`Bar` (symbol = 2)}  ;; using Bar to index here
        // would mean our first field is Symbol(2), ideally we want to have
        // Symbol(0) as the first.
        // 
        // ? 1. We can uses the class to resolve the symbol to a vec index by storing a HashMap<Symbol, usize> 
        // but this indirection may be costly>
        // ? 2. Store a symbol and value tuple (Symbol, Value) and do a linear scan on the vec. This is O(n) but fine for small number of fields
        // which is the likely case. We can also sort the vec by symbol to make it O(log n) but this may be costly on insertions.
        // ? 3. Every instance carries a fn pointer, which just switch cases on the symbol and returns the index. 
        // This is O(1) but may be costly on memory if we have many classes with many fields.
        // ? 4. Hybrid approach, for any Instance with less than 8 fields, we use a vec and linear scan, for more than 8 fields we use a hashtable.
        // * Favorite so far is ?2 and ?4; 
        // TODO: Implement both and benchmark
        Self {
            class: clazz,
            fields: vec![],
        }
    }

    /// takes a `property`: which is the name of this field at declaration e.g Struct Foo { bar: int }
    /// field `bar` is interned, with the interned symbol used to access its value at runtime 
    pub fn get_field(&self, property: SymbolU32) -> Option<Value> {
        for (s, v)  in &self.fields {
            if *s == property {
                return Some(v.clone());
            }
        }
        None
    }

    /// setter implicitly creates the field if it does not exist
    /// therefore guaranteed to always succeed.
    pub fn set_field(&mut self, key: SymbolU32, value: Value) {
        self.fields.push((key, value));
    }
}

impl Trace for LoxInstance {
    fn trace(&self, heap: &mut super::heap::Heap) {
        heap.mark_object(self.class);
        heap.mark_array(&self.fields);
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LoxClosure {
    pub function: Rc<Function>,
    pub upvalues: Vec<ObjId>,
    pub upvalue_count: usize,
}

// NOTE: Tests show its fine to collect closures / functions
// which can no longer be reached. For nested closures see `tests_closures_see_global_mutations`
// Although the LoxClosure object on the heap is collected. The closures still lives in the constant
// table of its enclosing function.
impl Trace for LoxClosure {
    fn trace(&self, heap: &mut super::heap::Heap) {
        // functions are static and will not be collected
        for id in &self.upvalues {
            heap.mark_object(*id);
        }
    }
}

impl Display for LoxClosure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.function.name.is_none() {
            writeln!(f, "script")
        } else {
            writeln!(
                f,
                "function: {} \n UPVALUES: {:?}\n",
                self.function, self.upvalues
            )
        }
    }
}

/// Open UpValue refer to an upvalue that points to a local variable still on the stack.
/// Closed refers to a variable moved to the Heap.
#[derive(Clone, Debug, PartialEq, PartialOrd)]
pub(crate) enum UpValueState {
    Open(usize),   // index into the vm's stack.
    Closed(Value), // captured after close_upvalues()
}

#[derive(Debug, Clone, Trace)]
pub(crate) enum GcValue {
    Instance(LoxInstance),
    Method(BoundMethod),
    // we trace through Objects to get to a class,
    // if unreachable through any objects we collect the Class except  classes declared globally
    // will surely not be collected because they are also declared in the global table.
    Class(LoxClass),
    Closure(LoxClosure),
    #[unsafe_ignore_trace]
    UpValue(UpValueState),
    List(LoxVec),
}

/// Heap is an arena where all objects live at runtime.
/// It is responsible for allocating (no real allocation separater from what rust provides) 
/// and collecting garbag.
/// It uses double dispatch where any object that implements `Trace` must call the appropriate 
/// method the heap needs  
pub(crate) struct Heap {
    pub objects: Vec<Option<GcObject>>,
    pub grey_stack: Vec<ObjId>,
    pub bytes_allocated: usize,
    pub next_gc: usize,
    pub gc_mode: GcMode,
    // ! Because of Rust's strict ownership hierarchy, we need a ptr to the vm, because the VM owns the heap and only
    // ! it can initiate garbage collection. During allocation, the Heap may need to discard some objects and needs the
    // ! Roots (Callframes, stacks, and global variables). 
    // ! This ptr can never be in a null state because the VM itself creates the Heap. 
    pub vm_ptr: *mut VM, 
}

impl Heap {
    pub fn new(gc_mode: GcMode) -> Self {
        Self {
            objects: vec![],
            grey_stack: vec![],
            bytes_allocated: 0,
            next_gc: GC_THRESHOLD,
            gc_mode,
            // start off as null, initialized by the VM 
            vm_ptr: null_mut()
        }
    }


    pub fn mark_roots(&mut self, roots: impl Iterator<Item = ObjId>) {
        for id in roots {
            self.mark_object(id);
        }
    }

    // mark the fields of a LoxInstance 
    fn mark_array(&mut self, arr: &[(SymbolU32, Value)]) {
        for (_, v) in arr {
            if let Value::Object(id) = v {
                self.mark_object(*id);
            }
        }
    }

    fn mark_stack(&mut self, stack: &[Value]) {
        for v in stack {
            if let Value::Object(id) = v {
                self.mark_object(*id);
            }
        }
    }

    fn mark_table(&mut self, hash_table: &HashTable) {
        for entry in hash_table.iter() {
            if let &Value::Object(id) = entry.get_value() {
                self.mark_object(id);
            }
        }
    }

    // call frames along with the VM's stack are for root, objects used here cannot be collected
    fn mark_frames(&mut self, frames: &[CallFrame]) {
        for f in frames {
            let id = f.closure_id;
            self.mark_object(id);
        }
    }

    pub fn mark_object(&mut self, id: ObjId) {
        if self.is_marked(id) {
            return;
        }
        self.set_marked(id, true);
        self.grey_stack.push(id);
    }

    pub fn trace_references(&mut self) {
        while let Some(id) = self.grey_stack.pop() {
            self.blacken_object(id);
        }
    }

    // The black set is the set of objects that can be shown to have no outgoing references 
    // to objects in the white set. Objects in the black set are not candidates for collection.
    fn blacken_object(&mut self, id: ObjId) {
        let addr = id.0;
        let obj = self.objects[addr].take().unwrap();
        obj.trace(self);
        self.objects[addr] = Some(obj);
    }

    pub fn sweep(&mut self) {
        for slot in self.objects.iter_mut() {
            match slot {
                Some(obj) if obj.is_marked => {
                    obj.is_marked = false; // reset for next cycle
                }
                slot => {
                    if let GcMode::Log = self.gc_mode {
                        let size: usize = std::mem::size_of::<GcObject>();
                        println!(
                            " collected {size} bytes (at {:p} for {:#?}",
                            slot,
                            slot.as_ref()
                        );
                    }
                    *slot = None;
                }
            }
        }
    }

    fn is_marked(&mut self, id: ObjId) -> bool {
        self.objects[id.0].as_ref().is_some_and(|obj| obj.is_marked)
    }

    fn set_marked(&mut self, id: ObjId, marked: bool) {
        if let Some(obj) = self.objects[id.0].as_mut() {
            obj.is_marked = marked;
        }
    }

    pub(crate) fn alloc(&mut self, object: GcObject) -> ObjId {
        if self.bytes_allocated > self.next_gc {
            self.collect_garbage();
        }
        let size = std::mem::size_of::<GcObject>();
        let mut id: usize = 0;
        // Look for an empty slot first (from a previous sweep)
        if let Some(slot) = self.objects.iter().position(|s| s.is_none()) {
            self.objects[slot] = Some(object);
            id = slot;
        } else {
            // No free slots, grow the vec
            self.objects.push(Some(object));
            id = self.objects.len() - 1;
        }

        self.bytes_allocated += size;
        let info = format!("allocate {size} bytes {:?}", self.objects[id].as_ref());
        self.gc_mode.info(&info);
        ObjId(id)
    }

    pub fn get_mut(&mut self, id: ObjId) -> &mut GcObject {
        self.objects[id.0]
            .as_mut()
            .expect("attempted to get a swept object")
    }

    pub fn get(&self, id: ObjId) -> &GcObject {
        self.objects[id.0]
            .as_ref()
            .expect("attempted to get a swept object")
    }

    // retuns clone of the upvalue, the value may be on the stack or heap
    pub fn get_upvalue(&self, id: ObjId, stack: &[Value]) -> Value {
        match &self.get(id).value {
            GcValue::UpValue(UpValueState::Open(slot)) => stack[*slot].clone(),
            GcValue::UpValue(UpValueState::Closed(val)) => val.clone(),
            _ => {
                panic!("Expected upvalue");
            }
        }
    }

    // sets the upvalue a (captured or semi-captured value used by a closure)
    // if the value is open i.e still on the stack, we set it in the stack slots
    // else it must be in the heap and we set the value on the heap
    pub fn set_upvalue(&mut self, id: ObjId, new_val: Value, stack: &mut [Value]) {
        // let open_slot = match &self.get(id).value { // get the GcOBject 
        //     // If its a Value that is used by a closure but still in scope (use)
        //     // return the slot (the index in the stack because the value is not yet on the heap)
        //     GcValue::UpValue(UpValueState::Open(slot)) => Some(*slot),
        //     _ => None,
        // };
        let upval = &mut self.get_mut(id).value;

        match upval {
            _ => panic!("Attempt to set UpValue but found a different Object"),
            GcValue::UpValue(UpValueState::Closed(v)) => *v = new_val,
            GcValue::UpValue(UpValueState::Open(stk_slot)) => stack[*stk_slot] = new_val,
        }
    }

    pub fn alloc_closure(&mut self, closure: LoxClosure) -> ObjId {
        self.alloc(GcObject {
            is_marked: false,
            value: GcValue::Closure(closure),
        })
    }

    // when a subclass inherits from a super class, all methods in the superclass are
    // moved into the subclass. 
    pub fn orchestrate_inherit(&mut self, superclass: ObjId, subclass: ObjId) -> bool {
        let super_obj = self.objects[superclass.0].clone();
        if super_obj.is_some() {
            if let Some(supa) = super_obj.unwrap().as_class()
                && let GcValue::Class(sub) = &mut self.objects[subclass.0].as_mut().unwrap().value
            {
                sub.methods.add_all(supa.methods);
                return true;
            }
            return false;
        }
        false
    }

    // prints log depending on gcmode and calls the VM to initiate the process
    fn collect_garbage(&mut self) {
        self.gc_mode.start();
        unsafe {
            // cool trickkkk
            (*self.vm_ptr).collect_garbage();
        }
        self.gc_mode.end();
    }
}
