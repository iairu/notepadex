class Greeter
  def initialize(name)
    @name = name
  end

  def hello
    puts "Hello, #{@name}!"
  end
end

Greeter.new("Ada").hello
