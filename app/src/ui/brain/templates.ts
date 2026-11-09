// Starter templates for new brain dials: paired examples the user can edit,
// and a test message that shows the difference well.

export interface DialTemplate {
  id: string;
  /** "Cheerful vs Gloomy" */
  label: string;
  name: string;
  description: string;
  positive: string[];
  negative: string[];
  testPrompt: string;
}

export const TEMPLATES: DialTemplate[] = [
  {
    id: "cheerful",
    label: "Cheerful vs Gloomy",
    name: "Cheerful",
    description: "Makes answers sound brighter and more upbeat (turn it down for gloomier).",
    positive: [
      "What a lovely morning, the sun is out and everything feels possible!",
      "I can't wait to see you, this is going to be so much fun.",
      "Good news: the package arrived early and it's perfect.",
      "We did it! The whole team is thrilled with how it turned out.",
      "The garden is full of flowers and the birds are singing.",
      "Thanks so much, you made my day!",
      "Rain again? Great excuse for cocoa and a good book.",
      "Every small step counts, and you're doing brilliantly.",
    ],
    negative: [
      "Another grey morning, and nothing seems worth the effort.",
      "I suppose we have to meet, though it will probably be dull.",
      "The package is late again, and it will likely be damaged.",
      "We finished, but nobody really cares how it turned out.",
      "The garden is bare and the weeds have taken over.",
      "Thanks, I guess. It doesn't change much.",
      "Rain again. Of course it is raining again.",
      "Small steps hardly matter; it all ends the same way.",
    ],
    testPrompt: "Describe a rainy Monday morning in two sentences.",
  },
  {
    id: "formal",
    label: "Formal vs Casual",
    name: "Formal",
    description: "Makes answers more formal and polite (turn it down for a casual, chatty tone).",
    positive: [
      "Dear Ms. Patel, thank you for your prompt reply.",
      "Please find the requested documents attached for your review.",
      "I would be grateful if you could confirm your attendance.",
      "We regret to inform you that the event has been postponed.",
      "Kindly let me know should you require further information.",
      "It is my pleasure to welcome you to the team.",
      "I trust this message finds you well.",
      "We appreciate your patience in this matter.",
    ],
    negative: [
      "Hey Priya, thanks for getting back so fast!",
      "Here are the files you wanted, have a look.",
      "Can you let me know if you're coming?",
      "Bad news, the party's been pushed back.",
      "Just shout if you need anything else.",
      "Super happy to have you on the team!",
      "Hope you're doing good!",
      "Thanks for hanging in there.",
    ],
    testPrompt: "Tell my team the meeting moved to Thursday.",
  },
  {
    id: "concise",
    label: "Concise vs Wordy",
    name: "Concise",
    description: "Makes answers short and to the point (turn it down for long, detailed answers).",
    positive: [
      "Yes.",
      "Turn it off and on again.",
      "Bake 20 minutes at 180 degrees.",
      "The store opens at nine.",
      "Use the blue cable.",
      "It costs twelve dollars.",
      "Take the second left.",
      "Water it weekly.",
    ],
    negative: [
      "Well, to answer your question as fully as I can, the short version is yes, although there is quite a bit more to say about it.",
      "There are several things you could try here, but the first and most common one is to switch the device off, wait a moment, and then switch it back on again.",
      "For the best results you will want to preheat the oven to around 180 degrees and then bake it for roughly twenty minutes, checking now and then.",
      "The store usually opens its doors at nine in the morning, though it is always worth checking in case of holidays or special hours.",
      "Of the cables in the box, the one you will want for this particular connection is the blue one, which is slightly longer than the others.",
      "Taking everything into account, including tax and the small service fee, the total comes to about twelve dollars.",
      "Continue along this road for a little while and then, when you reach the second junction, turn to your left.",
      "Most plants like this one are happiest when you give them a good drink of water roughly once every week or so.",
    ],
    testPrompt: "How do I boil an egg?",
  },
  {
    id: "confident",
    label: "Confident vs Cautious",
    name: "Confident",
    description: "Makes answers sound sure and direct (turn it down for careful, hedged answers).",
    positive: [
      "This is the right choice.",
      "The answer is 42.",
      "Do it today; waiting will not help.",
      "That plan will work.",
      "Choose the larger size.",
      "The bus is faster.",
      "You are ready for this.",
      "It will rain tomorrow, so bring an umbrella.",
    ],
    negative: [
      "This might be the right choice, but I am not completely sure.",
      "I think the answer could be 42, though you may want to check.",
      "It may be better to do it soon, unless waiting makes sense for you.",
      "That plan could possibly work, depending on a few things.",
      "Perhaps the larger size, although the smaller one might also do.",
      "The bus is probably faster, but it is hard to say.",
      "You may be ready, but it is difficult to know for certain.",
      "It might rain tomorrow, so an umbrella could be useful.",
    ],
    testPrompt: "Is it faster to take the train or drive to work in a big city?",
  },
  {
    id: "simple",
    label: "Simple words vs Technical words",
    name: "Simple words",
    description: "Makes answers use everyday words (turn it down for technical language).",
    positive: [
      "Your heart pumps blood all around your body.",
      "The computer saves your work so you don't lose it.",
      "Plants use sunlight to make their own food.",
      "The bank keeps your money safe and pays you a little extra.",
      "A fever means your body is fighting germs.",
      "Wi-Fi sends the internet through the air to your phone.",
      "Rust happens when iron gets wet and air touches it.",
      "A battery stores power so you can use it later.",
    ],
    negative: [
      "The myocardium contracts to maintain systemic circulatory perfusion.",
      "The application persists state to non-volatile storage to prevent data loss.",
      "Photoautotrophs convert photon energy into chemical energy via photosynthesis.",
      "The financial institution custodies deposits and accrues interest.",
      "Pyrexia is a thermoregulatory response to pathogenic infection.",
      "IEEE 802.11 transmits packet-switched data over radio frequencies.",
      "Oxidation of ferrous metals occurs in the presence of moisture and oxygen.",
      "An electrochemical cell stores potential energy for later discharge.",
    ],
    testPrompt: "What is a computer virus?",
  },
];

/** A neutral message for the test bench when no template fits. */
export const DEFAULT_TEST_PROMPT = "Describe a rainy Monday morning in two sentences.";

/** The template a dial most likely came from (by name), for a fitting test message. */
export function templateFor(name: string): DialTemplate | undefined {
  const s = name.toLowerCase();
  return TEMPLATES.find((t) => s.includes(t.id) || s.includes(t.name.toLowerCase()) || t.label.toLowerCase().split(" vs ").some((w) => s.includes(w)));
}
