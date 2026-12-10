# The instances and their base ids. A name here is the dictionary name, so
# CdhCore.cmdDisp and ReferenceDeployment.uhf stay what the GDS and the tests
# call them.

module CdhCore {
  instance cmdDisp: CommandDispatcher base id 0x01000000 queue size 10 priority 1
  instance fatalHandler: FatalHandler base id 0x01001000
  instance version: Version base id 0x01002000
}

module ReferenceDeployment {
  instance uplinkComQueue: QueueDepth base id 0x10004000
  instance uhf: Radio base id 0x10017000
  instance dataFrameAccumulator: FrameAccumulator base id 0x1001A000
  instance bootloaderTrigger: BootloaderTrigger base id 0x1001E000

  deployment topology ReferenceDeployment {
    instance CdhCore.cmdDisp
    instance CdhCore.fatalHandler
    instance CdhCore.version
    instance uplinkComQueue
    instance uhf
    instance dataFrameAccumulator
    instance bootloaderTrigger
  }
}
