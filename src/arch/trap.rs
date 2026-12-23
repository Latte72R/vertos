use crate::arch::csr::{
    SSTATUS_SPP, read_scause, read_sstatus, read_stval, write_sscratch, write_stvec,
};
use crate::arch::timer;
use core::arch::global_asm;

global_asm!(include_str!("../../boot/trap.S"));

#[repr(C)]
pub struct TrapFrame {
    pub ra: usize,
    pub gp: usize,
    pub tp: usize,

    pub t0: usize,
    pub t1: usize,
    pub t2: usize,
    pub t3: usize,
    pub t4: usize,
    pub t5: usize,
    pub t6: usize,

    pub a0: usize,
    pub a1: usize,
    pub a2: usize,
    pub a3: usize,
    pub a4: usize,
    pub a5: usize,
    pub a6: usize,
    pub a7: usize,

    pub s0: usize,
    pub s1: usize,
    pub s2: usize,
    pub s3: usize,
    pub s4: usize,
    pub s5: usize,
    pub s6: usize,
    pub s7: usize,
    pub s8: usize,
    pub s9: usize,
    pub s10: usize,
    pub s11: usize,

    pub sp: usize,
    pub sepc: usize,
}

// TrapFrame のサイズが想定どおりかをコンパイル時に検査する
const _: () = assert!(core::mem::size_of::<TrapFrame>() == 32 * core::mem::size_of::<usize>());

unsafe extern "C" {
    fn kernel_entry_trap();
}

pub fn init() {
    let addr = kernel_entry_trap as *const () as usize;

    // S-mode実行中はsscratchを0にする
    // 将来U-modeへ移行する際に，そのプロセスのkernel_stack_topへ変更する
    write_sscratch(0);
    write_stvec(addr);
}

#[unsafe(no_mangle)]
extern "C" fn handle_trap(frame: &mut TrapFrame) {
    let scause = read_scause();
    let stval = read_stval();

    const ENVIRONMENT_CALL_FROM_U_MODE: usize = 8;
    const SUPERVISOR_TIMER_INTERRUPT: usize = (1usize << 63) | 5;

    match scause {
        ENVIRONMENT_CALL_FROM_U_MODE => {
            frame.sepc = frame.sepc.checked_add(4).expect("user sepc overflow");
            crate::syscall::handle(frame);
        }

        SUPERVISOR_TIMER_INTERRUPT => {
            let from_user = read_sstatus() & SSTATUS_SPP == 0;

            timer::schedule_next_tick();

            if from_user {
                crate::process::yield_process();
            }
        }

        _ => {
            panic!(
                "unexpected trap\n  scause = {:#x}\n  sepc   = {:#x}\n  stval  = {:#x}",
                scause, frame.sepc, stval
            );
        }
    }
}
