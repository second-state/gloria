// A larger program: a one-way constraint solver, in the style of the DeltaBlue benchmark.
// A constraint has a strength. The planner selects a method for each constraint, so that the constraints
// with the largest strengths hold. The program uses classes with inheritance and many virtual calls.
const REQUIRED = 0, STRONG = 1, NORMAL = 2, WEAK = 3, WEAKEST = 4;

class Variable {
  constructor(name, value) {
    this.name = name;
    this.value = value;
    this.constraints = [];
    this.determinedBy = null;
    this.strength = WEAKEST;
    this.mark = 0;
    this.stay = true;
  }
}

class Constraint {
  constructor(strength) { this.strength = strength; }
  // Add the constraint to the graph and make it hold if that is possible.
  install(planner) {
    this.addToGraph();
    planner.incrementalAdd(this);
  }
  // Select the output. Return the constraint that lost its output, or null.
  satisfy(mark, planner) {
    this.chooseMethod(mark);
    if (!this.isSatisfied()) {
      if (this.strength === REQUIRED) throw new Error("a required constraint cannot hold");
      return null;
    }
    this.markInputs(mark);
    const out = this.output();
    const overridden = out.determinedBy;
    if (overridden !== null) overridden.markUnsatisfied();
    out.determinedBy = this;
    if (!planner.addPropagate(this, mark)) throw new Error("a cycle");
    out.mark = mark;
    return overridden;
  }
  remove(planner) {
    const out = this.isSatisfied() ? this.output() : null;
    this.markUnsatisfied();
    this.removeFromGraph();
    if (out !== null) planner.incrementalRemove(out);
  }
  isInput() { return false; }
}

class UnaryConstraint extends Constraint {
  constructor(v, strength) {
    super(strength);
    this.target = v;
    this.satisfied = false;
  }
  addToGraph() { this.target.constraints.push(this); this.satisfied = false; }
  removeFromGraph() {
    const list = this.target.constraints;
    list.splice(list.indexOf(this), 1);
    this.satisfied = false;
  }
  chooseMethod(mark) { this.satisfied = this.target.mark !== mark && this.strength < this.target.strength; }
  isSatisfied() { return this.satisfied; }
  markInputs(mark) {}
  output() { return this.target; }
  recalculate() {
    this.target.strength = this.strength;
    this.target.stay = !this.isInput();
    if (this.target.stay) this.execute();
  }
  markUnsatisfied() { this.satisfied = false; }
  inputsKnown(mark) { return true; }
  execute() {}
}

class StayConstraint extends UnaryConstraint {}

class EditConstraint extends UnaryConstraint {
  isInput() { return true; }
}

const NONE = 0, FORWARD = 1, BACKWARD = 2;

class BinaryConstraint extends Constraint {
  constructor(a, b, strength) {
    super(strength);
    this.a = a;
    this.b = b;
    this.direction = NONE;
  }
  addToGraph() {
    this.a.constraints.push(this);
    this.b.constraints.push(this);
    this.direction = NONE;
  }
  removeFromGraph() {
    let list = this.a.constraints;
    list.splice(list.indexOf(this), 1);
    list = this.b.constraints;
    list.splice(list.indexOf(this), 1);
    this.direction = NONE;
  }
  chooseMethod(mark) {
    if (this.a.mark === mark) {
      this.direction = this.b.mark !== mark && this.strength < this.b.strength ? FORWARD : NONE;
    } else if (this.b.mark === mark) {
      this.direction = this.strength < this.a.strength ? BACKWARD : NONE;
    } else if (this.a.strength > this.b.strength) {
      this.direction = this.strength < this.a.strength ? BACKWARD : NONE;
    } else {
      this.direction = this.strength < this.b.strength ? FORWARD : BACKWARD;
    }
  }
  isSatisfied() { return this.direction !== NONE; }
  markInputs(mark) { this.input().mark = mark; }
  input() { return this.direction === FORWARD ? this.a : this.b; }
  output() { return this.direction === FORWARD ? this.b : this.a; }
  recalculate() {
    const i = this.input(), o = this.output();
    o.strength = this.strength > i.strength ? this.strength : i.strength;
    o.stay = i.stay;
    if (o.stay) this.execute();
  }
  markUnsatisfied() { this.direction = NONE; }
  inputsKnown(mark) {
    const i = this.input();
    return i.mark === mark || i.stay || i.determinedBy === null;
  }
}

class EqualityConstraint extends BinaryConstraint {
  execute() { this.output().value = this.input().value; }
}

class ScaleConstraint extends BinaryConstraint {
  constructor(src, scale, offset, dest, strength) {
    super(src, dest, strength);
    this.scale = scale;
    this.offset = offset;
  }
  addToGraph() {
    super.addToGraph();
    this.scale.constraints.push(this);
    this.offset.constraints.push(this);
  }
  removeFromGraph() {
    super.removeFromGraph();
    let list = this.scale.constraints;
    list.splice(list.indexOf(this), 1);
    list = this.offset.constraints;
    list.splice(list.indexOf(this), 1);
  }
  markInputs(mark) {
    super.markInputs(mark);
    this.scale.mark = this.offset.mark = mark;
  }
  execute() {
    if (this.direction === FORWARD) this.b.value = this.a.value * this.scale.value + this.offset.value;
    else this.a.value = ((this.b.value - this.offset.value) / this.scale.value) | 0;
  }
  recalculate() {
    const i = this.input(), o = this.output();
    o.strength = this.strength > i.strength ? this.strength : i.strength;
    o.stay = i.stay && this.scale.stay && this.offset.stay;
    if (o.stay) this.execute();
  }
}

class Planner {
  constructor() { this.currentMark = 0; }
  newMark() { return ++this.currentMark; }
  incrementalAdd(c) {
    const mark = this.newMark();
    let overridden = c.satisfy(mark, this);
    while (overridden !== null) overridden = overridden.satisfy(mark, this);
  }
  incrementalRemove(out) {
    out.determinedBy = null;
    out.strength = WEAKEST;
    out.stay = true;
    const unsatisfied = this.removePropagateFrom(out);
    for (let strength = REQUIRED; strength <= WEAKEST; strength++) {
      for (let i = 0; i < unsatisfied.length; i++) {
        const u = unsatisfied[i];
        if (u.strength === strength) this.incrementalAdd(u);
      }
    }
  }
  // Recalculate the variables downstream of the constraint `c`. Return false if there is a cycle.
  addPropagate(c, mark) {
    const todo = [c];
    while (todo.length > 0) {
      const d = todo.pop();
      if (d.output().mark === mark) {
        this.incrementalRemove(c.output());
        return false;
      }
      d.recalculate();
      this.addConsumers(d.output(), todo);
    }
    return true;
  }
  removePropagateFrom(out) {
    const unsatisfied = [];
    const todo = [out];
    while (todo.length > 0) {
      const v = todo.pop();
      for (let i = 0; i < v.constraints.length; i++) {
        const c = v.constraints[i];
        if (!c.isSatisfied()) unsatisfied.push(c);
      }
      const determining = v.determinedBy;
      for (let i = 0; i < v.constraints.length; i++) {
        const next = v.constraints[i];
        if (next !== determining && next.isSatisfied()) {
          next.recalculate();
          todo.push(next.output());
        }
      }
    }
    return unsatisfied;
  }
  addConsumers(v, list) {
    const determining = v.determinedBy;
    for (let i = 0; i < v.constraints.length; i++) {
      const c = v.constraints[i];
      if (c !== determining && c.isSatisfied()) list.push(c);
    }
  }
  // Make the list of constraints to execute, in order, after the given input constraints change.
  makePlan(sources) {
    const mark = this.newMark();
    const plan = [];
    const todo = sources.slice();
    while (todo.length > 0) {
      const c = todo.pop();
      if (c.output().mark !== mark && c.inputsKnown(mark)) {
        plan.push(c);
        c.output().mark = mark;
        this.addConsumers(c.output(), todo);
      }
    }
    return plan;
  }
}

function change(planner, v, value) {
  const edit = new EditConstraint(v, STRONG);
  edit.install(planner);
  const plan = planner.makePlan([edit]);
  for (let round = 0; round < 10; round++) {
    v.value = value;
    for (let i = 0; i < plan.length; i++) plan[i].execute();
  }
  edit.remove(planner);
}

// A chain of equal variables. A change of the first variable must reach the last one.
function chain(n) {
  const planner = new Planner();
  let first = null, last = null, prev = null;
  for (let i = 0; i <= n; i++) {
    const v = new Variable("v" + i, 0);
    if (prev !== null) new EqualityConstraint(prev, v, REQUIRED).install(planner);
    if (i === 0) first = v;
    if (i === n) last = v;
    prev = v;
  }
  new StayConstraint(last, NORMAL).install(planner);
  const edit = new EditConstraint(first, STRONG);
  edit.install(planner);
  const plan = planner.makePlan([edit]);
  let sum = 0;
  for (let i = 0; i < 100; i++) {
    first.value = i;
    for (let j = 0; j < plan.length; j++) plan[j].execute();
    if (last.value !== i) throw new Error("the chain is broken");
    sum += last.value;
  }
  return sum;
}

// Pairs of variables with dest = src * scale + offset. Change the sources, the scale, and the offset.
function projection(n) {
  const planner = new Planner();
  const scale = new Variable("scale", 10);
  const offset = new Variable("offset", 1000);
  let src = null, dst = null;
  const dests = [];
  for (let i = 0; i < n; i++) {
    src = new Variable("src" + i, i);
    dst = new Variable("dst" + i, i);
    dests.push(dst);
    new StayConstraint(src, NORMAL).install(planner);
    new ScaleConstraint(src, scale, offset, dst, REQUIRED).install(planner);
  }
  change(planner, src, 17);
  if (dst.value !== 1170) throw new Error("projection 1");
  change(planner, dst, 1050);
  if (src.value !== 5) throw new Error("projection 2");
  change(planner, scale, 5);
  let sum = 0;
  for (let i = 0; i < n - 1; i++) {
    if (dests[i].value !== i * 5 + 1000) throw new Error("projection 3");
    sum += dests[i].value;
  }
  change(planner, offset, 2000);
  for (let i = 0; i < n - 1; i++) {
    if (dests[i].value !== i * 5 + 2000) throw new Error("projection 4");
    sum += dests[i].value;
  }
  return sum;
}

function run() {
  let sum = 0;
  for (let round = 0; round < 40; round++) sum = (sum + chain(100) + projection(100)) | 0;
  return sum;
}
run();
