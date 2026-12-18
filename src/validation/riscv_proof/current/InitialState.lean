import ModelState
import InitValues
namespace CompilerLabCurrent
open LeanRV64DExecutable LeanRV64DExecutable.Functions Sail Sail.ArchSem
def codeMemory (m : Std.ExtHashMap Nat (BitVec 8)) : Std.ExtHashMap Nat (BitVec 8) :=
  m
    |>.insert 2147483648 51#8
    |>.insert 2147483649 6#8
    |>.insert 2147483650 181#8
    |>.insert 2147483651 0#8
    |>.insert 2147483652 147#8
    |>.insert 2147483653 6#8
    |>.insert 2147483654 16#8
    |>.insert 2147483655 1#8
    |>.insert 2147483656 19#8
    |>.insert 2147483657 245#8
    |>.insert 2147483658 246#8
    |>.insert 2147483659 3#8
    |>.insert 2147483660 147#8
    |>.insert 2147483661 6#8
    |>.insert 2147483662 0#8
    |>.insert 2147483663 4#8
    |>.insert 2147483664 51#8
    |>.insert 2147483665 135#8
    |>.insert 2147483666 166#8
    |>.insert 2147483667 64#8
    |>.insert 2147483668 179#8
    |>.insert 2147483669 150#8
    |>.insert 2147483670 165#8
    |>.insert 2147483671 0#8
    |>.insert 2147483672 51#8
    |>.insert 2147483673 215#8
    |>.insert 2147483674 229#8
    |>.insert 2147483675 0#8
    |>.insert 2147483676 147#8
    |>.insert 2147483677 5#8
    |>.insert 2147483678 0#8
    |>.insert 2147483679 0#8
    |>.insert 2147483680 99#8
    |>.insert 2147483681 4#8
    |>.insert 2147483682 5#8
    |>.insert 2147483683 0#8
    |>.insert 2147483684 147#8
    |>.insert 2147483685 5#8
    |>.insert 2147483686 7#8
    |>.insert 2147483687 0#8
    |>.insert 2147483688 51#8
    |>.insert 2147483689 229#8
    |>.insert 2147483690 182#8
    |>.insert 2147483691 0#8
    |>.insert 2147483692 51#8
    |>.insert 2147483693 69#8
    |>.insert 2147483694 166#8
    |>.insert 2147483695 0#8
    |>.insert 2147483696 103#8
    |>.insert 2147483697 128#8
    |>.insert 2147483698 0#8
    |>.insert 2147483699 0#8

noncomputable def initialState (s : MState) (x y ra sp : BitVec 64) : MState :=
  { s with mem := codeMemory s.mem, regs := s.regs
    |>.insert Register.PC (2147483648#64)
    |>.insert Register.nextPC (2147483648#64)
    |>.insert Register.cur_privilege (Privilege.Machine)
    |>.insert Register.misa (initMisa)
    |>.insert Register.mstatus (initMstatus)
    |>.insert Register.hart_state (HartState.HART_ACTIVE ())
    |>.insert Register.mhartid (default)
    |>.insert Register.elp (default)
    |>.insert Register.mcountinhibit (0#32)
    |>.insert Register.pma_regions (initPmaRegions)
    |>.insert Register.mip (default)
    |>.insert Register.mie (default)
    |>.insert Register.mseccfg (default)
    |>.insert Register.menvcfg (default)
    |>.insert Register.senvcfg (default)
    |>.insert Register.hgeie (default)
    |>.insert Register.satp (default)
    |>.insert Register.mtvec (default)
    |>.insert Register.mideleg (default)
    |>.insert Register.medeleg (default)
    |>.insert Register.tcontrol (default)
    |>.insert Register.triggers (default)
    |>.insert Register.written_trigger_index (default)
    |>.insert Register.mcyclecfg (default)
    |>.insert Register.minstretcfg (default)
    |>.insert Register.pmpcfg_n (default)
    |>.insert Register.pmpaddr_n (default)
    |>.insert Register.mtime (default)
    |>.insert Register.mtimecmp (BitVec.allOnes 64)
    |>.insert Register.minstret (default)
    |>.insert Register.mcycle (default)
    |>.insert Register.minstret_increment (default)
    |>.insert Register.sig_meip (default)
    |>.insert Register.sig_seip (default)
    |>.insert Register.sig_msip (default)
    |>.insert Register.sig_ssip (default)
    |>.insert Register.msip (default)
    |>.insert Register.htif_tohost_base (default)
    |>.insert Register.htif_done (default)
    |>.insert Register.x1 (ra)
    |>.insert Register.x2 (sp)
    |>.insert Register.x10 (x)
    |>.insert Register.x11 (y)
  }
end CompilerLabCurrent
