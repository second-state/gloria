// A larger program: a scheduler of an operating system kernel, in the style of the Richards benchmark.
// Tasks have priorities and exchange packets through queues. The program uses linked lists, method calls
// through one call site with four kinds of task, and integer state.
var IDLE = 0, WORKER = 1, HANDLER_A = 2, HANDLER_B = 3, DEVICE_A = 4, DEVICE_B = 5;
var KIND_DEVICE = 0, KIND_WORK = 1;
var DATA_SIZE = 4;

function Packet(link, target, kind) {
  this.link = link;
  this.target = target;
  this.kind = kind;
  this.value = 0;
  this.data = [0, 0, 0, 0];
}
// Add this packet to the end of a queue. Return the head of the queue.
Packet.prototype.appendTo = function (queue) {
  this.link = null;
  if (queue === null) return this;
  var p = queue;
  while (p.link !== null) p = p.link;
  p.link = this;
  return queue;
};

function Task(scheduler, id, priority, queue, next) {
  this.scheduler = scheduler;
  this.id = id;
  this.priority = priority;
  this.queue = queue;
  this.next = next;
  this.running = false;
  this.waiting = true;
  this.held = false;
}
Task.prototype.receive = function (packet) {
  if (this.queue === null) {
    this.queue = packet;
    // A task with a higher priority runs before the task that sent the packet.
    if (this.priority > this.scheduler.current.priority) return this;
  } else {
    this.queue = packet.appendTo(this.queue);
  }
  return this.scheduler.current;
};
Task.prototype.step = function () {
  var packet = null;
  if (this.waiting && this.queue !== null) {
    packet = this.queue;
    this.queue = packet.link;
    this.waiting = false;
  }
  return this.work(packet);
};

function IdleTask(scheduler, id, count) {
  Task.call(this, scheduler, id, 0, null, null);
  this.waiting = false;
  this.seed = 1;
  this.count = count;
}
IdleTask.prototype = Object.create(Task.prototype);
IdleTask.prototype.work = function (packet) {
  this.count--;
  if (this.count === 0) return this.scheduler.hold();
  if ((this.seed & 1) === 0) {
    this.seed = this.seed >> 1;
    return this.scheduler.release(DEVICE_A);
  }
  this.seed = (this.seed >> 1) ^ 0xD008;
  return this.scheduler.release(DEVICE_B);
};

function WorkerTask(scheduler, id, priority, queue) {
  Task.call(this, scheduler, id, priority, queue, null);
  this.target = HANDLER_A;
  this.letter = 0;
}
WorkerTask.prototype = Object.create(Task.prototype);
WorkerTask.prototype.work = function (packet) {
  if (packet === null) return this.scheduler.wait();
  this.target = this.target === HANDLER_A ? HANDLER_B : HANDLER_A;
  packet.target = this.target;
  packet.value = 0;
  for (var i = 0; i < DATA_SIZE; i++) {
    this.letter++;
    if (this.letter > 26) this.letter = 1;
    packet.data[i] = this.letter;
  }
  return this.scheduler.send(packet);
};

function HandlerTask(scheduler, id, priority, queue) {
  Task.call(this, scheduler, id, priority, queue, null);
  this.workQueue = null;
  this.deviceQueue = null;
}
HandlerTask.prototype = Object.create(Task.prototype);
HandlerTask.prototype.work = function (packet) {
  if (packet !== null) {
    if (packet.kind === KIND_WORK) this.workQueue = packet.appendTo(this.workQueue);
    else this.deviceQueue = packet.appendTo(this.deviceQueue);
  }
  if (this.workQueue !== null) {
    var work = this.workQueue;
    var n = work.value;
    if (n < DATA_SIZE) {
      if (this.deviceQueue !== null) {
        var dev = this.deviceQueue;
        this.deviceQueue = dev.link;
        dev.value = work.data[n];
        work.value = n + 1;
        return this.scheduler.send(dev);
      }
    } else {
      this.workQueue = work.link;
      return this.scheduler.send(work);
    }
  }
  return this.scheduler.wait();
};

function DeviceTask(scheduler, id, priority) {
  Task.call(this, scheduler, id, priority, null, null);
  this.pending = null;
}
DeviceTask.prototype = Object.create(Task.prototype);
DeviceTask.prototype.work = function (packet) {
  if (packet === null) {
    if (this.pending === null) return this.scheduler.wait();
    var p = this.pending;
    this.pending = null;
    return this.scheduler.send(p);
  }
  this.pending = packet;
  this.scheduler.checksum = (this.scheduler.checksum * 31 + packet.value) & 0xffffff;
  return this.scheduler.hold();
};

function Scheduler() {
  this.tasks = [null, null, null, null, null, null];
  this.list = null;
  this.current = null;
  this.sent = 0;
  this.holds = 0;
  this.checksum = 0;
}
Scheduler.prototype.add = function (task) {
  task.next = this.list;
  this.list = task;
  this.tasks[task.id] = task;
};
Scheduler.prototype.run = function () {
  this.current = this.list;
  while (this.current !== null) {
    var t = this.current;
    if (t.held || (t.waiting && t.queue === null)) {
      this.current = t.next;
    } else {
      this.current = t.step();
    }
  }
};
Scheduler.prototype.hold = function () {
  this.holds++;
  this.current.held = true;
  return this.current.next;
};
Scheduler.prototype.wait = function () {
  this.current.waiting = true;
  return this.current;
};
Scheduler.prototype.release = function (id) {
  var t = this.tasks[id];
  t.held = false;
  return t.priority > this.current.priority ? t : this.current;
};
Scheduler.prototype.send = function (packet) {
  var t = this.tasks[packet.target];
  this.sent++;
  packet.link = null;
  packet.target = this.current.id;
  return t.receive(packet);
};

function simulate(count) {
  var s = new Scheduler();
  s.add(new IdleTask(s, IDLE, count));
  var q = new Packet(null, WORKER, KIND_WORK);
  q = new Packet(q, WORKER, KIND_WORK);
  s.add(new WorkerTask(s, WORKER, 1000, q));
  q = new Packet(null, DEVICE_A, KIND_DEVICE);
  q = new Packet(q, DEVICE_A, KIND_DEVICE);
  q = new Packet(q, DEVICE_A, KIND_DEVICE);
  s.add(new HandlerTask(s, HANDLER_A, 2000, q));
  q = new Packet(null, DEVICE_B, KIND_DEVICE);
  q = new Packet(q, DEVICE_B, KIND_DEVICE);
  q = new Packet(q, DEVICE_B, KIND_DEVICE);
  s.add(new HandlerTask(s, HANDLER_B, 3000, q));
  s.add(new DeviceTask(s, DEVICE_A, 4000));
  s.add(new DeviceTask(s, DEVICE_B, 5000));
  s.run();
  return s.sent + ":" + s.holds + ":" + s.checksum;
}

function run() {
  var out = "";
  for (var i = 0; i < 12; i++) out = simulate(10000);
  return out;
}
run();
