extern crate alloc;

use crate::arch::context::{enter_user, initialize_stack, switch_context};
use crate::error::{Error, Result};
use crate::memory::Pages;
use crate::mutex::Mutex;

const KERNEL_STACK_PAGES: usize = 2;
const USER_STACK_PAGES: usize = 2;
const PROCESSES_MAX: usize = 8;

pub type ProcessEntry = extern "C" fn() -> isize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessState {
    Idle,
    Runnable,
    Stopped,
    Exited(isize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessControl {
    Terminate(isize),
    Stop,
    Continue,
}

#[derive(Debug)]
pub struct Process {
    pid: usize,
    parent_pid: Option<usize>,
    state: ProcessState,
    sp: usize,
    stack: Option<Pages>,
    entry: Option<ProcessEntry>,
    user_stack: Option<Pages>,
    user_argument: usize,
}

impl Process {
    pub fn new(pid: usize, parent_pid: Option<usize>, entry: ProcessEntry) -> Option<Self> {
        let mut stack = Pages::alloc(KERNEL_STACK_PAGES)?;
        let sp = initialize_stack(&mut stack, process_entry_trampoline)?;

        Some(Self {
            pid,
            parent_pid,
            state: ProcessState::Runnable,
            sp,
            stack: Some(stack),
            entry: Some(entry),
            user_stack: None,
            user_argument: 0,
        })
    }

    fn new_user(pid: usize, parent_pid: Option<usize>, argument: usize) -> Option<Self> {
        let mut stack = Pages::alloc(KERNEL_STACK_PAGES)?;
        let sp = initialize_stack(&mut stack, user_entry_trampoline)?;
        let user_stack = Pages::alloc(USER_STACK_PAGES)?;

        Some(Self {
            pid,
            parent_pid,
            state: ProcessState::Runnable,
            sp,
            stack: Some(stack),
            entry: None,
            user_stack: Some(user_stack),
            user_argument: argument,
        })
    }

    fn new_idle() -> Self {
        Self {
            pid: 0,
            parent_pid: None,
            state: ProcessState::Idle,
            sp: 0,
            stack: None,
            entry: None,
            user_stack: None,
            user_argument: 0,
        }
    }

    pub fn pid(&self) -> usize {
        self.pid
    }

    pub fn state(&self) -> ProcessState {
        self.state
    }

    pub fn stack_pointer(&self) -> usize {
        self.sp
    }

    pub fn stack_start(&self) -> Option<usize> {
        self.stack.as_ref().map(|stack| stack.start_address())
    }

    pub fn stack_end(&self) -> Option<usize> {
        self.stack
            .as_ref()
            .map(|stack| stack.start_address() + stack.size())
    }

    pub fn parent_pid(&self) -> Option<usize> {
        self.parent_pid
    }

    /// Switches execution from this process to `next`.
    ///
    /// # Safety
    ///
    /// - Both processes must remain alive until execution switches back.
    /// - Their kernel stacks must not be freed.
    /// - `next.sp` must point to a valid ContextFrame.
    pub unsafe fn switch_to(&mut self, next: &Process) {
        let previous_sp = core::ptr::addr_of_mut!(self.sp);
        let next_sp = core::ptr::addr_of!(next.sp);

        unsafe {
            switch_context(previous_sp, next_sp);
        }
    }
}

struct SwitchContext {
    previous_sp_ptr: *mut usize,
    next_sp_ptr: *const usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitResult {
    Running,
    Stopped,
    Exited(isize),
}

#[derive(Debug)]
pub struct ProcessManager {
    processes: [Option<Process>; PROCESSES_MAX],
    current_index: usize,
    next_pid: usize,
}

impl ProcessManager {
    pub fn new() -> Self {
        let mut processes = core::array::from_fn(|_| None);
        processes[0] = Some(Process::new_idle());

        Self {
            processes,
            current_index: 0,
            next_pid: 1,
        }
    }

    fn create_process(&mut self, entry: extern "C" fn() -> isize) -> Option<usize> {
        let index = self.processes.iter().position(Option::is_none)?;
        let pid = self.next_pid;
        let next_pid = self.next_pid.checked_add(1)?;
        let parent_pid = Some(self.current_pid());
        let process = Process::new(pid, parent_pid, entry)?;
        self.processes[index] = Some(process);
        self.next_pid = next_pid;
        Some(pid)
    }

    fn create_user_process(&mut self, argument: usize) -> Option<usize> {
        let index = self.processes.iter().position(Option::is_none)?;
        let pid = self.next_pid;
        let next_pid = self.next_pid.checked_add(1)?;
        let parent_pid = Some(self.current_pid());
        let process = Process::new_user(pid, parent_pid, argument)?;
        self.processes[index] = Some(process);
        self.next_pid = next_pid;
        Some(pid)
    }

    pub fn process_count(&self) -> usize {
        self.processes.iter().filter(|slot| slot.is_some()).count()
    }

    pub fn runnable_process_count(&self) -> usize {
        self.processes
            .iter()
            .flatten()
            .filter(|process| process.state == ProcessState::Runnable)
            .count()
    }

    pub fn current_pid(&self) -> usize {
        self.processes[self.current_index]
            .as_ref()
            .map_or(0, |p| p.pid())
    }

    fn next_runnable_index(&self) -> usize {
        let process_count = self.processes.len();

        for offset in 1..=process_count {
            let index = (self.current_index + offset) % process_count;

            if self.processes[index]
                .as_ref()
                .map_or(false, |p| p.state() == ProcessState::Runnable)
            {
                return index;
            }
        }

        0
    }

    fn prepare_yield(&mut self) -> Option<SwitchContext> {
        let previous = self.current_index;
        let next = self.next_runnable_index();

        if previous == next {
            return None;
        }

        let processes = self.processes.as_mut_ptr();

        let previous_process = unsafe {
            (*processes.add(previous))
                .as_mut()
                .expect("current process slot is empty")
        };

        let next_process = unsafe {
            (*processes.add(next))
                .as_ref()
                .expect("next process slot is empty")
        };

        // SAFETY:
        // - previous and next are valid indices in processes.
        let previous_sp_ptr = core::ptr::addr_of_mut!(previous_process.sp);
        let next_sp_ptr = core::ptr::addr_of!(next_process.sp);

        self.current_index = next;

        Some(SwitchContext {
            previous_sp_ptr,
            next_sp_ptr,
        })
    }

    fn release_exited_resources(&mut self) {
        for (index, slot) in self.processes.iter_mut().enumerate() {
            if index == self.current_index {
                continue;
            }

            let Some(process) = slot.as_mut() else {
                continue;
            };

            if matches!(process.state, ProcessState::Exited(_)) {
                process.stack = None;
                process.entry = None;
                process.user_stack = None;
                process.sp = 0;
            }
        }
    }

    fn try_wait(&mut self, parent_pid: usize, child_pid: usize) -> Result<WaitResult> {
        let index = self
            .processes
            .iter()
            .position(|slot| {
                slot.as_ref()
                    .is_some_and(|process| process.pid == child_pid)
            })
            .ok_or(Error::NoSuchProcess)?;

        let child = self.processes[index]
            .as_ref()
            .expect("located process slot must not be empty");

        if child.parent_pid != Some(parent_pid) {
            return Err(Error::NotAChildProcess);
        }

        match child.state {
            ProcessState::Runnable => Ok(WaitResult::Running),

            ProcessState::Stopped => Ok(WaitResult::Stopped),

            ProcessState::Exited(code) => {
                self.processes[index] = None;
                Ok(WaitResult::Exited(code))
            }

            ProcessState::Idle => Err(Error::NotAChildProcess),
        }
    }

    fn control_process(
        &mut self,
        requester_pid: usize,
        pid: usize,
        control: ProcessControl,
    ) -> Result<()> {
        let process = self
            .processes
            .iter_mut()
            .flatten()
            .find(|process| process.pid == pid)
            .ok_or(Error::NoSuchProcess)?;

        if process.parent_pid != Some(requester_pid) {
            return Err(Error::NotAChildProcess);
        }

        process.state = match (process.state, control) {
            (ProcessState::Runnable | ProcessState::Stopped, ProcessControl::Terminate(code)) => {
                ProcessState::Exited(code)
            }
            (ProcessState::Runnable | ProcessState::Stopped, ProcessControl::Stop) => {
                ProcessState::Stopped
            }
            (ProcessState::Runnable | ProcessState::Stopped, ProcessControl::Continue) => {
                ProcessState::Runnable
            }
            (ProcessState::Idle | ProcessState::Exited(_), _) => {
                return Err(Error::InvalidProcessState);
            }
        };

        Ok(())
    }
}

impl Default for ProcessManager {
    fn default() -> Self {
        Self::new()
    }
}

static ROOT_PROCESS_MANAGER: Mutex<Option<ProcessManager>> = Mutex::new(None);

pub fn init() {
    let mut root = ROOT_PROCESS_MANAGER.lock();

    assert!(root.is_none(), "process manager is already initialized");

    *root = Some(ProcessManager::new());
}

pub fn create_process(entry: extern "C" fn() -> isize) -> Option<usize> {
    let mut root = ROOT_PROCESS_MANAGER.lock();
    let manager = root.as_mut()?;

    manager.create_process(entry)
}

pub fn create_user_process(argument: usize) -> Option<usize> {
    let mut root = ROOT_PROCESS_MANAGER.lock();
    let manager = root.as_mut()?;

    manager.create_user_process(argument)
}

fn release_exited_resources() {
    let mut root = ROOT_PROCESS_MANAGER.lock();
    let manager = root.as_mut().expect("process manager is not initialized");

    manager.release_exited_resources();
}

fn switch_process(context: SwitchContext) {
    // SAFETY: Both pointers refer to stable Process slots.
    unsafe {
        switch_context(context.previous_sp_ptr, context.next_sp_ptr);
    }
}

pub fn yield_process() {
    let switch_info = {
        let mut root = ROOT_PROCESS_MANAGER.lock();
        let manager = root.as_mut().expect("process manager is not initialized");
        manager.prepare_yield()
    };

    if let Some(switch_info) = switch_info {
        switch_process(switch_info);
    }

    release_exited_resources();
}

fn current_process_entry() -> ProcessEntry {
    let root = ROOT_PROCESS_MANAGER.lock();
    let manager = root.as_ref().expect("process manager is not initialized");
    let current = &manager.processes[manager.current_index];

    current
        .as_ref()
        .expect("current process is not initialized")
        .entry
        .expect("current process has no entry function")
}

extern "C" fn process_entry_trampoline() -> ! {
    release_exited_resources();

    let entry = current_process_entry();
    let exit_code = entry();

    exit_process(exit_code);
}

fn current_user_context() -> (usize, usize, usize, usize) {
    let root = ROOT_PROCESS_MANAGER.lock();
    let manager = root.as_ref().expect("process manager is not initialized");
    let process = manager.processes[manager.current_index]
        .as_ref()
        .expect("current process is not initialized");

    let user_stack = process
        .user_stack
        .as_ref()
        .expect("current process has no user stack");
    let user_stack_top = user_stack.start_address() + user_stack.size();
    let kernel_stack_top = process
        .stack_end()
        .expect("current process has no kernel stack");

    (
        crate::user_image::entry(),
        user_stack_top,
        process.user_argument,
        kernel_stack_top,
    )
}

extern "C" fn user_entry_trampoline() -> ! {
    release_exited_resources();

    let (entry, user_stack_top, argument, kernel_stack_top) = current_user_context();

    // SAFETY: Both stacks are owned by the current process and remain allocated
    // until that process exits. The user image was copied before scheduling.
    unsafe {
        enter_user(entry, user_stack_top, argument, kernel_stack_top);
    }
}

pub fn exit_process(exit_code: isize) -> ! {
    let switch_info = {
        let mut root = ROOT_PROCESS_MANAGER.lock();
        let manager = root.as_mut().expect("process manager is not initialized");
        // 現在ProcessをExited(exit_code)にする
        let current = &mut manager.processes[manager.current_index]
            .as_mut()
            .expect("current process slot is empty");
        current.state = ProcessState::Exited(exit_code);
        // 次のRunnable Processを選ぶ
        manager.prepare_yield()
    };

    // switch_contextする
    if let Some(switch_info) = switch_info {
        switch_process(switch_info);
    }

    panic!("exited process was resumed");
}

pub fn process_state(pid: usize) -> Option<ProcessState> {
    let root = ROOT_PROCESS_MANAGER.lock();
    let manager = root.as_ref()?;

    manager
        .processes
        .iter()
        .flatten()
        .find(|process| process.pid == pid)
        .map(|process| process.state)
}

pub fn try_wait_process(child_pid: usize) -> Result<WaitResult> {
    let mut root = ROOT_PROCESS_MANAGER.lock();
    let manager = root.as_mut().expect("process manager is not initialized");

    let parent_pid = manager.current_pid();
    manager.try_wait(parent_pid, child_pid)
}

pub fn control_process(pid: usize, control: ProcessControl) -> Result<()> {
    let mut root = ROOT_PROCESS_MANAGER.lock();
    let manager = root.as_mut().expect("process manager is not initialized");
    let requester_pid = manager.current_pid();

    manager.control_process(requester_pid, pid, control)?;
    manager.release_exited_resources();
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: usize,
    pub parent_pid: Option<usize>,
    pub state: ProcessState,
}

pub fn process_info(slot: usize) -> Option<ProcessInfo> {
    let root = ROOT_PROCESS_MANAGER.lock();
    let manager = root.as_ref()?;
    let process = manager.processes.get(slot)?.as_ref()?;

    Some(ProcessInfo {
        pid: process.pid(),
        parent_pid: process.parent_pid(),
        state: process.state(),
    })
}

pub fn current_user_stack_contains(start: usize, end: usize) -> bool {
    let root = ROOT_PROCESS_MANAGER.lock();
    let manager = root.as_ref().expect("process manager is not initialized");
    let process = manager.processes[manager.current_index]
        .as_ref()
        .expect("current process is not initialized");

    let Some(stack) = process.user_stack.as_ref() else {
        return false;
    };

    let stack_start = stack.start_address();
    let stack_end = stack_start + stack.size();

    stack_start <= start && start <= end && end <= stack_end
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arch::context::CONTEXT_SIZE;
    use crate::arch::csr::read_satp;

    extern "C" fn return_zero() -> isize {
        0
    }

    extern "C" fn return_ten() -> isize {
        assert_eq!(read_satp(), 0);

        10
    }

    #[test_case]
    fn idle_and_normal_processes_are_initialized() {
        // プロセスが正しく初期化されているかを確認するテスト

        let manager = ProcessManager::new();
        let idle = manager.processes[0].as_ref().expect("PID 0 must exist");

        assert_eq!(idle.pid(), 0);
        assert_eq!(idle.state(), ProcessState::Idle);
        assert_eq!(idle.stack_start(), None);
        assert!(idle.user_stack.is_none());
        assert_eq!(manager.current_pid(), 0);

        let process = Process::new(1, Some(0), return_zero).expect("failed to create process");

        let sp = process.stack_pointer();
        let stack_start = process
            .stack_start()
            .expect("normal process must have a kernel stack");
        let stack_end = process
            .stack_end()
            .expect("normal process must have a kernel stack");

        assert_eq!(process.pid(), 1);
        assert_eq!(process.state(), ProcessState::Runnable);
        assert_eq!(sp % 16, 0);
        assert!(stack_start <= sp);
        assert!(sp + CONTEXT_SIZE <= stack_end);
        assert!(process.user_stack.is_none());
    }

    #[test_case]
    fn user_process_has_separate_kernel_and_user_stacks() {
        let process = Process::new_user(1, Some(0), 42).expect("failed to create user process");
        let kernel_start = process.stack_start().unwrap();
        let kernel_end = process.stack_end().unwrap();
        let user_stack = process.user_stack.as_ref().unwrap();
        let user_start = user_stack.start_address();
        let user_end = user_start + user_stack.size();

        assert!(kernel_end <= user_start || user_end <= kernel_start);
        assert_eq!(process.user_argument, 42);
        assert!(process.entry.is_none());
    }

    #[test_case]
    fn current_user_stack_contains_only_the_callers_user_stack() {
        let mut manager = ProcessManager::new();
        manager.create_user_process(1).unwrap();
        manager.create_user_process(2).unwrap();
        manager.current_index = 2;

        let current = manager.processes[manager.current_index].as_ref().unwrap();
        let stack = current.user_stack.as_ref().unwrap();
        let start = stack.start_address();
        let end = start + stack.size();
        let kernel = current.stack_start().unwrap();
        let other = manager.processes[1].as_ref().unwrap();
        let other_start = other.user_stack.as_ref().unwrap().start_address();

        let previous = ROOT_PROCESS_MANAGER.lock().replace(manager);
        assert!(current_user_stack_contains(start, end));
        assert!(current_user_stack_contains(end - 1, end));
        assert!(!current_user_stack_contains(kernel, kernel + 1));
        assert!(!current_user_stack_contains(other_start, other_start + 1));
        assert!(!current_user_stack_contains(start - 1, start + 1));
        assert!(!current_user_stack_contains(end - 1, end + 1));
        *ROOT_PROCESS_MANAGER.lock() = previous;
    }

    #[test_case]
    fn timer_preempts_syscall_free_loops_and_restores_registers() {
        use core::sync::atomic::{AtomicUsize, Ordering};

        static TURN: AtomicUsize = AtomicUsize::new(0);

        // Each process waits for its peer without yielding. Their stack addresses differ.
        #[unsafe(naked)]
        extern "C" fn guest(_turn: usize) -> ! {
            core::arch::naked_asm!(
                "la t1, {turn}",
                "mv t0, sp",
                "addi a1, sp, -8",
                "addi s2, sp, -16",
                "2:",
                "ld t2, 0(t1)",
                "bltz t2, 3f",
                "bne t2, a0, 2b",
                "bne t0, sp, 3f",
                "addi t2, sp, -8",
                "bne a1, t2, 3f",
                "addi t2, sp, -16",
                "bne s2, t2, 3f",
                "addi t2, a0, 1",
                "sd t2, 0(t1)",
                "addi a0, a0, 2",
                "li t2, 6",
                "bltu a0, t2, 2b",
                "li a0, 0",
                "j 4f",
                "3: li a0, 1",
                "li t2, -1",
                "sd t2, 0(t1)",
                "4: li a7, 3", // SYS_EXIT
                "ecall",
                turn = sym TURN,
            );
        }

        extern "C" fn start_guest() -> ! {
            let (_, user_sp, turn, kernel_sp) = current_user_context();
            // SAFETY: Bare mode maps the test code and both process-owned stacks.
            unsafe { enter_user(guest as *const () as usize, user_sp, turn, kernel_sp) }
        }

        TURN.store(0, Ordering::Relaxed);
        let mut manager = ProcessManager::new();
        let pids = [0, 1].map(|turn| manager.create_user_process(turn).unwrap());
        for process in manager.processes.iter_mut().flatten().skip(1) {
            process.sp = initialize_stack(process.stack.as_mut().unwrap(), start_guest).unwrap();
        }
        *ROOT_PROCESS_MANAGER.lock() = Some(manager);
        yield_process();
        assert_eq!(TURN.load(Ordering::Relaxed), 6);
        for pid in pids {
            assert_eq!(try_wait_process(pid), Ok(WaitResult::Exited(0)));
        }
    }

    #[test_case]
    fn process_manager_schedules_round_robin() {
        // プロセスがラウンドロビンスケジューリングされることを確認するテスト

        let mut manager = ProcessManager::new();

        let pid1 = manager
            .create_process(return_zero)
            .expect("failed to create process 1");

        let pid2 = manager
            .create_process(return_zero)
            .expect("failed to create process 2");

        assert_eq!(pid1, 1);
        assert_eq!(pid2, 2);
        assert_eq!(manager.process_count(), 3);

        // PID 0 → PID 1
        assert_eq!(manager.next_runnable_index(), 1);

        // PID 1 → PID 2
        manager.current_index = 1;
        assert_eq!(manager.next_runnable_index(), 2);

        // PID 2 → PID 1
        manager.current_index = 2;
        assert_eq!(manager.next_runnable_index(), 1);
    }

    #[test_case]
    fn stopped_process_is_skipped_until_continued() {
        let mut manager = ProcessManager::new();
        let pid1 = manager.create_process(return_zero).unwrap();
        manager.current_index = 1;
        let pid2 = manager.create_process(return_zero).unwrap();

        manager
            .control_process(pid1, pid2, ProcessControl::Stop)
            .unwrap();
        assert_eq!(manager.next_runnable_index(), 1);
        assert_eq!(manager.try_wait(pid1, pid2), Ok(WaitResult::Stopped));

        manager
            .control_process(pid1, pid2, ProcessControl::Continue)
            .unwrap();
        assert_eq!(manager.next_runnable_index(), 2);
        assert_eq!(manager.try_wait(pid1, pid2), Ok(WaitResult::Running));

        manager
            .control_process(pid1, pid2, ProcessControl::Terminate(143))
            .unwrap();
        assert_eq!(manager.try_wait(pid1, pid2), Ok(WaitResult::Exited(143)));
    }

    #[test_case]
    fn exited_process_is_waited_and_its_slot_is_reused() {
        // グローバルProcessManagerをテスト用の初期状態へ戻す
        let mut root = ROOT_PROCESS_MANAGER.lock();
        *root = Some(ProcessManager::new());
        drop(root);

        // PID 0から最初の子プロセスを作る
        let first_pid = create_process(return_ten).expect("failed to create first process");

        // 作成直後の子プロセスはまだ実行中
        match try_wait_process(first_pid) {
            Ok(WaitResult::Running) => {}
            other => panic!("expected Running, got {:?}", other),
        }

        // PIDとは別に、プロセステーブル上のindexを記録しておく
        let first_index = {
            let root = ROOT_PROCESS_MANAGER.lock();
            let manager = root.as_ref().expect("process manager is not initialized");

            manager
                .processes
                .iter()
                .position(|slot| {
                    slot.as_ref()
                        .is_some_and(|process| process.pid == first_pid)
                })
                .expect("first process is not in the process table")
        };

        // PID 0から子へ切り替える。
        // return_ten()が10を返し、子はExited(10)になる。
        // その後PID 0へ戻り、終了した子のスタックが解放される。
        yield_process();

        assert_eq!(read_satp(), 0);

        {
            let root = ROOT_PROCESS_MANAGER.lock();
            let manager = root.as_ref().expect("process manager is not initialized");

            let process = manager.processes[first_index]
                .as_ref()
                .expect("exited process must remain until wait");

            assert_eq!(process.pid, first_pid);
            assert_eq!(process.state, ProcessState::Exited(10));

            // 実行資源は解放するが、終了情報はwaitまで残す
            assert!(process.stack.is_none());
            assert!(process.entry.is_none());
            assert_eq!(process.sp, 0);
        }

        // 親であるPID 0が終了コードを受け取る
        match try_wait_process(first_pid) {
            Ok(WaitResult::Exited(code)) => assert_eq!(code, 10),
            other => panic!("expected Exited(10), got {:?}", other),
        }

        // wait後はプロセス情報も消える
        assert_eq!(process_state(first_pid), None);

        {
            let root = ROOT_PROCESS_MANAGER.lock();
            let manager = root.as_ref().expect("process manager is not initialized");

            assert!(manager.processes[first_index].is_none());
            assert_eq!(manager.process_count(), 1);
        }

        // 新しいプロセスを作る
        let second_pid = create_process(return_zero).expect("failed to create second process");

        // 空いたindexは再利用するが、PIDは再利用しない
        assert!(second_pid > first_pid);

        let second_index = {
            let root = ROOT_PROCESS_MANAGER.lock();
            let manager = root.as_ref().expect("process manager is not initialized");

            manager
                .processes
                .iter()
                .position(|slot| {
                    slot.as_ref()
                        .is_some_and(|process| process.pid == second_pid)
                })
                .expect("second process is not in the process table")
        };

        assert_eq!(second_index, first_index);

        // テスト終了前に2個目のプロセスも実行・回収する
        yield_process();

        match try_wait_process(second_pid) {
            Ok(WaitResult::Exited(code)) => assert_eq!(code, 0),
            other => panic!("expected Exited(0), got {:?}", other),
        }

        assert_eq!(process_state(second_pid), None);
    }
}
