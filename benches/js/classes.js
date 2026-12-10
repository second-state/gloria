// Classes: three levels of inheritance, super calls, getters, static methods, and private fields.
class Animal {
  #id;
  constructor(name, id) { this.name = name; this.#id = id; this.energy = 10; }
  get id() { return this.#id; }
  speak() { return 1; }
  eat(n) { this.energy = (this.energy + n) & 255; return this.energy; }
  static make(i) { return (i & 1) === 0 ? new Dog("d", i) : new Puppy("p", i); }
}
class Dog extends Animal {
  constructor(name, id) { super(name, id); this.tricks = 0; }
  speak() { return super.speak() + 2; }
  learn() { this.tricks++; return this.tricks; }
}
class Puppy extends Dog {
  constructor(name, id) { super(name, id); this.age = 1; }
  speak() { return super.speak() + 4; }
}
function run() {
  var sum = 0;
  var pets = [];
  for (var i = 0; i < 20000; i++) pets.push(Animal.make(i));
  for (var round = 0; round < 6; round++) {
    for (var j = 0; j < pets.length; j++) {
      var p = pets[j];
      sum = (sum + p.speak() + p.eat(j & 7) + p.learn() + p.id) | 0;
    }
  }
  return sum;
}
run();
