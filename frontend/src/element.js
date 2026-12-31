"use strict";

// Makes a node. Both pages of the app use it.
function element(tag, props = {}, ...children) {
  const { dataset, ...rest } = props;
  const node = Object.assign(document.createElement(tag), rest);
  // dataset is read-only on a node, so its keys go in one by one.
  if (dataset) Object.assign(node.dataset, dataset);
  node.append(...children);
  return node;
}
